//! Verbindet den Assistenten mit dem Spiel: Telemetrie hinein, Lenkung hinaus.
//!
//! Das Spiel ruft alles hier vom selben Faden aus auf. Die Karte lädt im Hintergrund.

use crate::einstellungen::{self, Einstellungen};
use crate::karte::{laden, Netz, Punkt};
use crate::regler::{Assistent, Ereignis, Grund, Masse, Messung, Zustand};
use crate::sdk::*;
use crate::system::{self, Lenkradknoepfe, Tastendruck, Ton};
use std::f64::consts::TAU;
use std::ffi::{c_char, c_void, CStr, CString};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

/// Platz für jeden Telemetriewert. Vektoren belegen mehrere Plätze hintereinander.
#[derive(Clone, Copy)]
#[repr(usize)]
enum Platz {
    Ort = 0, // x, y, z, Richtung
    Tempo = 4,
    Drehung = 5, // x, y, z
    Eingang = 8,
    Wirksam = 9,
    RadLinks = 10,
    RadRechts = 11,
    Bremse = 12,
    BlinkerLinks = 13,
    BlinkerRechts = 14,
    Warnblinker = 15,
    Auflieger = 16,
    Anzahl = 17,
}

static WERTE: [AtomicU64; Platz::Anzahl as usize] = [const { AtomicU64::new(0) }; Platz::Anzahl as usize];
/// Was als Nächstes ans Spiel geht, schon in dessen Zählweise (positiv heißt rechts)
static LENKUNG: AtomicU64 = AtomicU64::new(0);
/// Bilder seit der letzten Berechnung. Bleibt die Telemetrie aus, geht die Lenkung auf null.
static SEIT_BERECHNUNG: AtomicU32 = AtomicU32::new(0);
static GESENDET: AtomicBool = AtomicBool::new(false);
/// Bleibt nach dem ersten Laden im Speicher, auch wenn das Spiel die Plugins neu startet
static KARTE: OnceLock<Result<Netz, String>> = OnceLock::new();
static PLUGIN: Mutex<Option<Plugin>> = Mutex::new(None);

fn wert(p: Platz, versatz: usize) -> f64 {
    f64::from_bits(WERTE[p as usize + versatz].load(Relaxed))
}

fn setzen(platz: usize, w: f64) {
    if let Some(p) = WERTE.get(platz) {
        p.store(if w.is_finite() { w } else { 0.0 }.to_bits(), Relaxed);
    }
}

struct Protokoll {
    datei: Option<File>,
    spiel: Option<LogFn>,
}

impl Protokoll {
    fn neu(ordner: &[PathBuf], spiel: Option<LogFn>) -> Self {
        let datei = ordner.iter().find_map(|o| File::create(o.join("spurassistent.log")).ok());
        Protokoll { datei, spiel }
    }

    fn schreiben(&mut self, art: i32, text: &str) {
        if let Some(d) = &mut self.datei {
            let _ = writeln!(d, "{text}");
        }
        if let (Some(log), Ok(c)) = (self.spiel, CString::new(format!("[spurassistent] {text}"))) {
            unsafe { log(art, c.as_ptr()) };
        }
    }
}

struct Plugin {
    ein: Einstellungen,
    log: Protokoll,
    ordner: Vec<PathBuf>,
    assistent: Assistent,
    knoepfe: Option<Lenkradknoepfe>,
    lader: Option<JoinHandle<()>>,
    karte_gemeldet: bool,
    pause: bool,
    zeit: Option<u64>,
    dt: f64,
    /// Sekunden Fahrzeit seit dem Start, für die Aufzeichnung
    uhr: f64,
    taste: Tastendruck,
    druecke: u32,
    masse: Masse,
    auflieger: f64,
    fahrt: Option<BufWriter<File>>,
    naechste_zeile: f64,
    zuletzt_gelernt: f64,
}

impl Plugin {
    fn starten(log: Option<LogFn>) -> Self {
        let ordner: Vec<PathBuf> = system::eigener_ordner().into_iter().chain([std::env::temp_dir()]).collect();
        let mut log = Protokoll::neu(&ordner, log);
        log.schreiben(LOG_MESSAGE, concat!("Spurassistent ", env!("CARGO_PKG_VERSION")));
        let ini = ordner[0].join("spurassistent.ini");
        let (ein, hinweise) = match std::fs::read(&ini) {
            Ok(b) => einstellungen::lesen(&String::from_utf8_lossy(&b)),
            Err(_) => (Einstellungen::default(), vec!["keine spurassistent.ini gefunden, Vorgaben gelten".into()]),
        };
        for h in hinweise {
            log.schreiben(LOG_WARNING, &h);
        }
        let lader = KARTE.get().is_none().then(|| {
            std::thread::spawn(|| {
                let netz = catch_unwind(|| {
                    let ordner = system::spielordner().ok_or("Spielordner nicht gefunden")?;
                    let spiel = crate::archiv::Spiel::oeffnen(&ordner).map_err(|e| format!("{}: {e}", ordner.display()))?;
                    laden(&spiel, 2)
                });
                let _ = KARTE.set(netz.unwrap_or_else(|_| Err("Fehler beim Lesen der Karte".into())));
            })
        });
        let knoepfe =
            (ein.lenkradknopf > 0 || ein.knoepfe_melden).then(|| Lenkradknoepfe::beobachten(ein.lenkradknopf));
        Plugin {
            assistent: Assistent::neu(ein.regler.clone()),
            knoepfe,
            lader,
            ordner,
            log,
            ein,
            karte_gemeldet: false,
            pause: true,
            zeit: None,
            dt: 0.0,
            uhr: 0.0,
            taste: Tastendruck::neu(),
            druecke: 0,
            masse: Masse::default(),
            auflieger: 0.0,
            fahrt: None,
            naechste_zeile: 0.0,
            zuletzt_gelernt: 0.0,
        }
    }

    fn ton(&self, t: Ton) {
        system::spielen(t, self.ein.lautstaerke);
    }

    fn melden(&mut self, e: Ereignis) {
        let (kmh, uhr) = (wert(Platz::Tempo, 0) * 3.6, self.uhr);
        let stelle = format!("bei {:.0}/{:.0}, {kmh:.0} km/h", wert(Platz::Ort, 0), wert(Platz::Ort, 2));
        let (text, ton) = match e {
            Ereignis::Eingeschaltet => ("eingeschaltet".into(), Some(Ton::An)),
            Ereignis::Ausgeschaltet(Grund::Taste) => ("ausgeschaltet".into(), Some(Ton::Aus)),
            Ereignis::Ausgeschaltet(g) => (format!("ausgeschaltet: {}", g.text()), Some(Ton::Abgabe)),
            Ereignis::Uebernommen => ("lenkt".into(), Some(Ton::Vorwarnung)),
            // Wer selbst eingreift, weiß Bescheid und braucht keinen Alarm
            Ereignis::Abgegeben(g @ (Grund::Lenken | Grund::Bremse | Grund::Blinker)) => {
                (format!("gibt ab: {}", g.text()), Some(Ton::Aus))
            }
            Ereignis::Abgegeben(g @ Grund::Pause) => (format!("gibt ab: {}", g.text()), None),
            Ereignis::Abgegeben(g) => (format!("gibt ab: {}", g.text()), Some(Ton::Abgabe)),
            Ereignis::Vorwarnung(g) => (format!("gibt gleich ab: {}", g.text()), Some(Ton::Vorwarnung)),
            Ereignis::ZuSchnell => ("zu schnell für die nächste Kurve".into(), Some(Ton::Vorwarnung)),
        };
        self.log.schreiben(LOG_MESSAGE, &format!("{uhr:8.1} s  {text}  ({stelle})"));
        if let Some(t) = ton {
            self.ton(t);
        }
    }

    fn anhalten(&mut self, grund: Grund) {
        LENKUNG.store(0, Relaxed);
        if let Some(e) = self.assistent.anhalten(grund) {
            self.melden(e);
        }
    }

    fn umgeschaltet(&mut self) -> bool {
        let frisch = self.ein.taste.is_some_and(|t| self.taste.frisch(&t));
        let mut knopf = false;
        let mut gemeldet = None;
        if let Some(k) = &self.knoepfe {
            let d = k.druecke.load(Relaxed);
            knopf = d != self.druecke;
            self.druecke = d;
            let nr = k.letzter.swap(0, Relaxed);
            gemeldet = (self.ein.knoepfe_melden && nr > 0).then_some(nr);
        }
        if let Some(nr) = gemeldet {
            self.log.schreiben(LOG_MESSAGE, &format!("Lenkradknopf {nr} gedrückt"));
        }
        frisch || knopf
    }

    /// Einmal je Bild, nachdem alle Telemetriewerte da sind
    fn bild(&mut self) {
        if !self.karte_gemeldet {
            if let Some(k) = KARTE.get() {
                self.karte_gemeldet = true;
                match k {
                    Ok(n) => {
                        self.log.schreiben(LOG_MESSAGE, &format!("Karte gelesen: {}", n.bericht));
                        if self.ein.gleich_an && self.assistent.zustand() == Zustand::Aus {
                            let e = self.assistent.umschalten();
                            self.melden(e);
                        }
                    }
                    Err(e) => self.log.schreiben(LOG_ERROR, &format!("Karte nicht lesbar, Assistent bleibt aus: {e}")),
                }
            }
        }
        if self.umgeschaltet() {
            match KARTE.get() {
                Some(Ok(_)) => {
                    let e = self.assistent.umschalten();
                    self.melden(e);
                }
                _ => {
                    self.log.schreiben(LOG_WARNING, "Karte ist noch nicht bereit");
                    self.ton(Ton::Abgabe);
                }
            }
        }
        let Some(Ok(netz)) = KARTE.get() else { return };
        // Manchmal zeichnet das Spiel ein Bild, ohne dass Zeit vergangen ist
        if self.pause || self.dt <= 0.0 {
            return;
        }
        let dt = std::mem::take(&mut self.dt);
        self.uhr += dt;
        self.masse.auflieger = if wert(Platz::Auflieger, 0) > 0.5 { self.auflieger } else { 0.0 };
        self.assistent.masse = self.masse;
        let blinker = [Platz::BlinkerLinks, Platz::BlinkerRechts, Platz::Warnblinker].iter().any(|&p| wert(p, 0) > 0.5);
        let m = Messung {
            dt,
            ort: Punkt { x: wert(Platz::Ort, 0), y: wert(Platz::Ort, 1), z: wert(Platz::Ort, 2) },
            richtung: crate::karte::norm(wert(Platz::Ort, 3) * TAU),
            tempo: wert(Platz::Tempo, 0),
            gierrate: wert(Platz::Drehung, 1) * TAU,
            lenkung_eingang: wert(Platz::Eingang, 0),
            lenkung_wirksam: wert(Platz::Wirksam, 0),
            radwinkel: (wert(Platz::RadLinks, 0) + wert(Platz::RadRechts, 0)) * 0.5 * TAU,
            bremse: wert(Platz::Bremse, 0),
            blinker,
        };
        let aus = self.assistent.schritt(&m, netz);
        // Telemetrie zählt links positiv, der Lenkeingang des Spiels rechts
        LENKUNG.store((-aus.lenkung).to_bits(), Relaxed);
        SEIT_BERECHNUNG.store(0, Relaxed);
        if let Some(e) = aus.ereignis {
            self.melden(e);
        }
        if self.uhr - self.zuletzt_gelernt > 120.0 && aus.zustand == Zustand::Lenkt {
            self.zuletzt_gelernt = self.uhr;
            let (k, u) = self.assistent.gelernt();
            self.log.schreiben(LOG_MESSAGE, &format!("{:8.1} s  gelernt: Einschlag {k:.3}, Untersteuern {u:.5}", self.uhr));
        }
        if self.ein.aufzeichnung && self.uhr >= self.naechste_zeile {
            self.naechste_zeile = self.uhr + 0.1;
            self.aufzeichnen(&m, &aus);
        }
    }

    fn aufzeichnen(&mut self, m: &Messung, aus: &crate::regler::Ausgabe) {
        if self.fahrt.is_none() {
            let datei = self.ordner.iter().find_map(|o| File::create(o.join("spurassistent_fahrt.csv")).ok());
            let Some(mut d) = datei.map(BufWriter::new) else {
                self.ein.aufzeichnung = false;
                return;
            };
            let _ = writeln!(d, "zeit_s,x,y,z,richtung,kmh,gierrate,eingang,wirksam,radwinkel,bremse,blinker,zustand,gesendet,person,links_m,rest_m,einschlag,untersteuern");
            self.fahrt = Some(d);
        }
        let (k, u) = self.assistent.gelernt();
        let l = aus.lage.unwrap_or_default();
        if let Some(d) = &mut self.fahrt {
            let _ = writeln!(
                d,
                "{:.2},{:.2},{:.2},{:.2},{:.4},{:.1},{:.4},{:.4},{:.4},{:.4},{:.2},{},{:?},{:.4},{:.4},{:.3},{:.0},{:.3},{:.5}",
                self.uhr, m.ort.x, m.ort.y, m.ort.z, m.richtung, m.tempo * 3.6, m.gierrate, m.lenkung_eingang,
                m.lenkung_wirksam, m.radwinkel, m.bremse, m.blinker as u8, aus.zustand, aus.lenkung,
                self.assistent.person(), l.links, l.rest, k, u
            );
        }
    }

    /// Maße von LKW und Auflieger, kommen beim Laden und bei jedem Wechsel
    fn konfiguration(&mut self, id: &str, merkmale: &[(String, u32, Wert)]) {
        let bool_ = |name: &str, i: u32| {
            merkmale.iter().any(|m| m.0 == name && m.1 == i && m.2.art == BOOL && unsafe { m.2.inhalt.bool_ } != 0)
        };
        // z zeigt im Fahrzeug nach hinten
        let z = |m: &(String, u32, Wert)| (m.2.art == FVECTOR).then(|| unsafe { m.2.inhalt.fvector }[2] as f64);
        let raeder: Vec<(u32, f64)> =
            merkmale.iter().filter(|m| m.0 == "wheel.position").filter_map(|m| Some((m.1, z(m)?))).collect();
        let mittel = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
        if id == "truck" {
            let (gelenkt, starr): (Vec<(u32, f64)>, Vec<(u32, f64)>) =
                raeder.iter().copied().partition(|r| bool_("wheel.steerable", r.0));
            let starr: Vec<f64> = starr.iter().map(|r| r.1).collect();
            let Some(hinten) = mittel(&starr) else { return };
            // Mitgelenkte Hinterachsen zählen nicht zur Vorderachse
            let vorn: Vec<f64> = gelenkt.iter().map(|r| r.1).filter(|&z| z < hinten).collect();
            let Some(vorn) = mittel(&vorn) else { return };
            self.masse = Masse { vorderachse: -vorn, hinterachse: -hinten, auflieger: 0.0 };
            self.anhalten(Grund::Versetzt);
            let text = format!("LKW: Radstand {:.2} m, Hinterachse {:.2} m hinter dem Ursprung", hinten - vorn, hinten);
            self.log.schreiben(LOG_MESSAGE, &text);
        } else if id == "trailer.0" || id == "trailer" {
            let haken = merkmale.iter().find(|m| m.0 == "hook.position").and_then(z);
            let achsen = mittel(&raeder.iter().map(|r| r.1).collect::<Vec<_>>());
            let neu = match (haken, achsen) {
                (Some(h), Some(a)) => (a - h).clamp(0.0, 14.0),
                _ => 0.0,
            };
            if (neu - self.auflieger).abs() > 0.01 {
                self.auflieger = neu;
                self.log.schreiben(LOG_MESSAGE, &format!("Auflieger: {neu:.1} m vom Zapfen bis zu den Achsen"));
            }
        }
    }

    fn beenden(mut self) {
        LENKUNG.store(0, Relaxed);
        // Beide Fäden müssen fertig sein, bevor das Spiel die DLL entlädt
        if let Some(l) = self.lader.take() {
            let _ = l.join();
        }
        self.knoepfe = None;
        system::stille();
        self.log.schreiben(LOG_MESSAGE, "beendet");
    }
}

/// Ein Fehler im Plugin schaltet nur den Assistenten ab und nie das Spiel
fn geschuetzt<R>(ersatz: R, f: impl FnOnce() -> R) -> R {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        LENKUNG.store(0, Relaxed);
        ersatz
    })
}

fn mit_plugin(f: impl FnOnce(&mut Plugin)) {
    geschuetzt((), || {
        // Nach einem Fehler bleibt das Schloss vergiftet und das Plugin damit aus
        if let Ok(mut p) = PLUGIN.try_lock() {
            if let Some(p) = p.as_mut() {
                f(p);
            }
        }
    });
}

unsafe fn text<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        ""
    } else {
        CStr::from_ptr(p).to_str().unwrap_or("")
    }
}

unsafe extern "system" fn kanal(_: *const c_char, _: u32, w: *const Wert, kontext: *mut c_void) {
    let Some(w) = w.as_ref() else { return };
    let platz = kontext as usize;
    match w.art {
        BOOL => setzen(platz, (w.inhalt.bool_ != 0) as u8 as f64),
        FLOAT => setzen(platz, w.inhalt.float as f64),
        FVECTOR => (0..3).for_each(|i| setzen(platz + i, w.inhalt.fvector[i] as f64)),
        DPLACEMENT => {
            let d = w.inhalt.dplacement;
            (0..3).for_each(|i| setzen(platz + i, d.ort[i]));
            setzen(platz + 3, d.lage[0] as f64);
        }
        _ => {}
    }
}

unsafe extern "system" fn ereignis(art: u32, info: *const c_void, _: *mut c_void) {
    mit_plugin(|p| match art {
        EREIGNIS_FRAME_START => {
            if let Some(f) = (info as *const FrameStart).as_ref() {
                let jetzt = f.simulations_zeit_ohne_pause;
                if let Some(alt) = p.zeit.replace(jetzt) {
                    p.dt += jetzt.saturating_sub(alt) as f64 * 1e-6;
                    // Nach einem langen Hänger nicht so tun, als wäre normal gefahren worden
                    if p.dt > 0.5 {
                        p.dt = 0.0;
                        p.anhalten(Grund::Versetzt);
                    }
                }
            }
        }
        EREIGNIS_FRAME_END => p.bild(),
        EREIGNIS_PAUSE => {
            p.pause = true;
            p.anhalten(Grund::Pause);
        }
        EREIGNIS_WEITER => p.pause = false,
        EREIGNIS_KONFIGURATION => {
            if let Some(k) = (info as *const Konfiguration).as_ref() {
                let mut merkmale = Vec::new();
                let mut m = k.merkmale;
                while !m.is_null() && !(*m).name.is_null() && merkmale.len() < 4096 {
                    merkmale.push((text((*m).name).to_string(), (*m).index, (*m).wert));
                    m = m.add(1);
                }
                p.konfiguration(text(k.id), &merkmale);
            }
        }
        _ => {}
    });
}

#[no_mangle]
pub unsafe extern "system" fn scs_telemetry_init(version: u32, start: *const TelemetrieStart) -> Ergebnis {
    geschuetzt(GENERIC_ERROR, || {
        let Some(s) = start.as_ref().filter(|_| matches!(version, TELEMETRIE_1_00 | TELEMETRIE_1_01)) else {
            return UNSUPPORTED;
        };
        if text(s.gemeinsam.spiel_id) != "eut2" {
            return UNSUPPORTED; // die Karte passt nur zu Euro Truck Simulator 2
        }
        let mut plugin = Plugin::starten(s.gemeinsam.log);
        let mut fehlt = Vec::new();
        for e in
            [EREIGNIS_FRAME_START, EREIGNIS_FRAME_END, EREIGNIS_PAUSE, EREIGNIS_WEITER, EREIGNIS_KONFIGURATION]
        {
            if (s.ereignis_an)(e, ereignis, null_mut()) != OK {
                fehlt.push(format!("Ereignis {e}"));
            }
        }
        let kanaele: [(&CStr, u32, u32, Platz, bool); 12] = [
            (c"truck.world.placement", NIL, DPLACEMENT, Platz::Ort, true),
            (c"truck.speed", NIL, FLOAT, Platz::Tempo, true),
            (c"truck.local.velocity.angular", NIL, FVECTOR, Platz::Drehung, true),
            (c"truck.input.steering", NIL, FLOAT, Platz::Eingang, true),
            (c"truck.effective.steering", NIL, FLOAT, Platz::Wirksam, true),
            (c"truck.wheel.steering", 0, FLOAT, Platz::RadLinks, true),
            (c"truck.wheel.steering", 1, FLOAT, Platz::RadRechts, true),
            (c"truck.input.brake", NIL, FLOAT, Platz::Bremse, true),
            (c"truck.lblinker", NIL, BOOL, Platz::BlinkerLinks, true),
            (c"truck.rblinker", NIL, BOOL, Platz::BlinkerRechts, true),
            (c"truck.hazard.warning", NIL, BOOL, Platz::Warnblinker, false),
            (c"trailer.connected", NIL, BOOL, Platz::Auflieger, false),
        ];
        for (name, index, art, platz, wichtig) in kanaele {
            let r = (s.kanal_an)(name.as_ptr(), index, art, 0, kanal, platz as usize as *mut c_void);
            if r != OK && wichtig {
                fehlt.push(format!("{} ({r})", name.to_string_lossy()));
            }
        }
        if !fehlt.is_empty() {
            plugin.log.schreiben(LOG_ERROR, &format!("Das Spiel liefert nicht alle Werte, Plugin bleibt aus: {}", fehlt.join(", ")));
            plugin.beenden();
            return GENERIC_ERROR;
        }
        match PLUGIN.lock() {
            Ok(mut p) => *p = Some(plugin),
            Err(_) => return GENERIC_ERROR,
        }
        OK
    })
}

#[no_mangle]
pub unsafe extern "system" fn scs_telemetry_shutdown() {
    geschuetzt((), || {
        // Auch nach einem Fehler sauber beenden, damit kein Faden in der entladenen DLL weiterläuft
        let p = PLUGIN.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(p) = p {
            p.beenden();
        }
    });
}

unsafe extern "system" fn eingabe(aus: *mut EingabeEreignis, merker: u32, _: *mut c_void) -> Ergebnis {
    if merker & ERSTER_IM_BILD != 0 {
        GESENDET.store(false, Relaxed);
        if SEIT_BERECHNUNG.fetch_add(1, Relaxed) > 20 {
            LENKUNG.store(0, Relaxed);
            SEIT_BERECHNUNG.store(21, Relaxed);
        }
    }
    let Some(aus) = aus.as_mut() else { return NOT_FOUND };
    if GESENDET.swap(true, Relaxed) {
        return NOT_FOUND;
    }
    aus.eingang = 0;
    aus.inhalt.float = (f64::from_bits(LENKUNG.load(Relaxed)) as f32).clamp(-1.0, 1.0);
    OK
}

#[no_mangle]
pub unsafe extern "system" fn scs_input_init(version: u32, start: *const EingabeStart) -> Ergebnis {
    geschuetzt(GENERIC_ERROR, || {
        let Some(s) = start.as_ref().filter(|_| version == EINGABE_1_00) else { return UNSUPPORTED };
        if text(s.gemeinsam.spiel_id) != "eut2" {
            return UNSUPPORTED;
        }
        let eingang = Eingang { name: c"steering".as_ptr(), anzeige: c"Lenkung".as_ptr(), art: FLOAT, _fuell: 0 };
        let geraet = Geraet {
            name: c"spurassistent".as_ptr(),
            anzeige: c"Spurassistent".as_ptr(),
            art: GERAET_SEMANTISCH,
            anzahl: 1,
            eingaenge: &eingang,
            kontext: null_mut(),
            aktiv: None,
            ereignis: eingabe,
        };
        (s.geraet_an)(&geraet)
    })
}

#[no_mangle]
pub extern "system" fn scs_input_shutdown() {
    LENKUNG.store(0, Relaxed);
}
