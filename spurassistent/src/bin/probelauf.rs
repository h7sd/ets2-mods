//! Spielt das Spiel: lädt die fertige DLL, meldet sich wie Euro Truck Simulator 2 an,
//! liefert Telemetrie eines nachgebildeten LKW und fährt mit der Lenkung, die zurückkommt.
//!
//! Aufruf: probelauf <DLL> <Spielordner> <leerer Arbeitsordner>

use spurassistent::archiv::Spiel;
use spurassistent::fahrmodell::{Fahrt, Lkw, Zufall, DT};
use spurassistent::karte::{laden, Netz, SpurNr};
use spurassistent::sdk::*;
use spurassistent::spur::{Pfad, PfadEnde};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(modul: *mut c_void, name: *const c_char) -> *mut c_void;
    fn FreeLibrary(modul: *mut c_void) -> i32;
    fn VirtualProtect(ort: *mut c_void, laenge: usize, schutz: u32, alt: *mut u32) -> i32;
}

// ---------- Nachgemachte Tastatur ----------

const UMSCHALT: i32 = 0x10;
const STRG: i32 = 0x11;
const ALT: i32 = 0x12;
const WINDOWS: i32 = 0x5B;
const F8: i32 = 0x77;

static TASTEN: Mutex<Vec<i32>> = Mutex::new(Vec::new());
static IM_SPIEL: AtomicBool = AtomicBool::new(true);

unsafe extern "system" fn taste_unten(code: i32) -> i16 {
    if TASTEN.lock().unwrap().contains(&code) { i16::MIN } else { 0 }
}

/// Das Fenster im Vordergrund gehört dem Spiel (also diesem Programm) oder einem anderen
unsafe extern "system" fn fenster_prozess(_: *mut c_void, prozess: *mut u32) -> u32 {
    *prozess = if IM_SPIEL.load(Relaxed) { std::process::id() } else { 4 };
    1
}

/// Lenkt eine Windows-Funktion, die die DLL benutzt, auf eine eigene um. Nur in diesem Programm.
unsafe fn umlenken(modul: *mut c_void, funktion: &CStr, ziel: *const c_void) {
    let basis = modul as *mut u8;
    let zahl = |ort: usize| basis.add(ort).cast::<u32>().read_unaligned() as usize;
    let mut eintrag = zahl(zahl(0x3C) + 24 + 112 + 8);
    while zahl(eintrag + 12) != 0 {
        let (namen, plaetze) = (zahl(eintrag), zahl(eintrag + 16));
        for i in 0.. {
            let name = basis.add(namen + i * 8).cast::<u64>().read_unaligned();
            if name == 0 {
                break;
            }
            if name >> 63 == 0 && CStr::from_ptr(basis.add(name as usize + 2).cast()) == funktion {
                let platz = basis.add(plaetze + i * 8).cast::<*const c_void>();
                let mut alt = 0;
                assert!(VirtualProtect(platz.cast(), 8, 4, &mut alt) != 0);
                platz.write(ziel);
                VirtualProtect(platz.cast(), 8, alt, &mut alt);
                return;
            }
        }
        eintrag += 20;
    }
    panic!("die DLL benutzt {funktion:?} nicht");
}

#[derive(Default)]
struct Wirt {
    ereignisse: HashMap<u32, (Option<EreignisFn>, usize)>,
    kanaele: HashMap<(String, u32), (KanalFn, usize, u32)>,
    geraet: Option<unsafe extern "system" fn(*mut EingabeEreignis, u32, *mut c_void) -> Ergebnis>,
    geraet_art: u32,
    geraet_eingang: String,
    meldungen: Vec<String>,
}

thread_local! {
    static WIRT: RefCell<Wirt> = RefCell::default();
}

fn wirt<R>(f: impl FnOnce(&mut Wirt) -> R) -> R {
    WIRT.with(|w| f(&mut w.borrow_mut()))
}

unsafe fn text(p: *const c_char) -> String {
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

unsafe extern "system" fn log(_: i32, t: *const c_char) {
    let t = text(t);
    println!("    {t}");
    wirt(|w| w.meldungen.push(t));
}
unsafe extern "system" fn ereignis_an(e: u32, f: EreignisFn, k: *mut c_void) -> Ergebnis {
    wirt(|w| w.ereignisse.insert(e, (Some(f), k as usize)));
    OK
}
unsafe extern "system" fn ereignis_ab(e: u32) -> Ergebnis {
    wirt(|w| w.ereignisse.remove(&e));
    OK
}
unsafe extern "system" fn kanal_an(n: *const c_char, i: u32, art: u32, _: u32, f: KanalFn, k: *mut c_void) -> Ergebnis {
    wirt(|w| w.kanaele.insert((text(n), i), (f, k as usize, art)));
    OK
}
unsafe extern "system" fn kanal_ab(n: *const c_char, i: u32, _: u32) -> Ergebnis {
    wirt(|w| w.kanaele.remove(&(text(n), i)));
    OK
}
unsafe extern "system" fn geraet_an(g: *const Geraet) -> Ergebnis {
    let g = &*g;
    wirt(|w| {
        w.geraet = Some(g.ereignis);
        w.geraet_art = g.art;
        w.geraet_eingang = format!("{} / {} ({} Eingang)", text(g.name), text((*g.eingaenge).name), g.anzahl);
    });
    OK
}

fn ereignis(e: u32, info: *const c_void) {
    if let Some((Some(f), k)) = wirt(|w| w.ereignisse.get(&e).copied()) {
        unsafe { f(e, info, k as *mut c_void) };
    }
}

fn kanal(name: &str, index: u32, w: Wert) {
    if let Some((f, k, art)) = wirt(|x| x.kanaele.get(&(name.to_string(), index)).copied()) {
        assert_eq!(art, w.art, "Werttyp von {name}");
        let n = CString::new(name).unwrap();
        unsafe { f(n.as_ptr(), index, &w, k as *mut c_void) };
    }
}

fn zahl(x: f64) -> Wert {
    Wert::neu(FLOAT, WertInhalt { float: x as f32 })
}

fn schalter(x: bool) -> Wert {
    Wert::neu(BOOL, WertInhalt { bool_: x as u8 })
}

/// Fragt die Lenkung ab wie das Spiel: so lange, bis nichts mehr kommt. Positiv heißt rechts.
fn lenkung_holen() -> f64 {
    let f = wirt(|w| w.geraet).expect("kein Eingabegerät angemeldet");
    let (mut wert, mut merker) = (0.0, ERSTER_IM_BILD);
    for _ in 0..10 {
        let mut e = EingabeEreignis { eingang: 99, inhalt: EingabeInhalt { _groesse: [0.0; 6] } };
        match unsafe { f(&mut e, merker, null_mut()) } {
            OK => {
                assert_eq!(e.eingang, 0);
                wert = unsafe { e.inhalt.float } as f64;
            }
            NOT_FOUND => return wert,
            r => panic!("Eingabegerät meldet Fehler {r}"),
        }
        merker = 0;
    }
    panic!("Eingabegerät hört nicht auf zu senden");
}

struct Lauf {
    fahrt: Fahrt,
    zufall: Zufall,
    zeit: u64,
    hand: f64,
    bremse: f64,
    blinker: bool,
    plugin: f64,
    laengstes_bild: Duration,
}

impl Lauf {
    fn bild(&mut self) {
        let f = &self.fahrt;
        let eingang = (self.hand + self.plugin).clamp(-1.0, 1.0);
        let m = f.messung(eingang, &mut self.zufall);
        let u = std::f64::consts::TAU;
        self.zeit += (DT * 1e6) as u64;
        let start = FrameStart::neu(self.zeit);
        let t = Instant::now();
        ereignis(EREIGNIS_FRAME_START, &start as *const _ as *const c_void);
        let richtung = (m.richtung / u).rem_euclid(1.0);
        kanal("truck.world.placement", NIL, Wert::placement([m.ort.x, m.ort.y, m.ort.z], [richtung as f32, 0.0, 0.0]));
        kanal("truck.speed", NIL, zahl(m.tempo));
        let dreh = [0.0, (m.gierrate / u) as f32, 0.0];
        kanal("truck.local.velocity.angular", NIL, Wert::neu(FVECTOR, WertInhalt { fvector: dreh }));
        kanal("truck.input.steering", NIL, zahl(eingang));
        kanal("truck.effective.steering", NIL, zahl(m.lenkung_wirksam));
        kanal("truck.wheel.steering", 0, zahl(m.radwinkel / u));
        kanal("truck.wheel.steering", 1, zahl(m.radwinkel / u));
        kanal("truck.input.brake", NIL, zahl(self.bremse));
        kanal("truck.lblinker", NIL, schalter(self.blinker));
        ereignis(EREIGNIS_FRAME_END, std::ptr::null());
        self.plugin = -lenkung_holen();
        self.laengstes_bild = self.laengstes_bild.max(t.elapsed());
        self.fahrt.schritt((self.hand + self.plugin).clamp(-1.0, 1.0), 0.0);
    }
}

fn konfiguration(id: &str, merkmale: &[(&CStr, u32, Wert)]) {
    let mut liste: Vec<BenannterWert> =
        merkmale.iter().map(|m| BenannterWert::neu(m.0.as_ptr(), m.1, m.2)).collect();
    liste.push(BenannterWert::neu(std::ptr::null(), NIL, zahl(0.0)));
    let id = CString::new(id).unwrap();
    let k = Konfiguration { id: id.as_ptr(), merkmale: liste.as_ptr() };
    ereignis(EREIGNIS_KONFIGURATION, &k as *const _ as *const c_void);
}

fn vektor(z: f64) -> Wert {
    Wert::neu(FVECTOR, WertInhalt { fvector: [0.0, 0.0, z as f32] })
}

/// Autobahnspur mit genug freier Strecke, deren Verlauf die Bedingung erfüllt. Die bekommt den Weg und die Stelle darauf.
fn strecke(netz: &Netz, laenge: f64, passt: impl Fn(&Pfad, f64) -> bool) -> SpurNr {
    (0..netz.strassen.len() as u32)
        .step_by(7)
        .map(|stueck| SpurNr { stueck, unter: 0 })
        .find(|&nr| {
            let (p, w) = netz.bogen(nr).bei(0.5);
            netz.artname(nr).contains("hw 2 lanes 2m")
                && Pfad::beginnen(netz, &p, w).is_some_and(|mut pf| {
                    pf.verlaengern(netz, &p, laenge + 300.0);
                    pf.ende == PfadEnde::Offen && passt(&pf, pf.lage(&p).s)
                })
        })
        .expect("keine passende Autobahn gefunden")
}
struct Pruefung(usize);

impl Pruefung {
    fn gilt(&mut self, gut: bool, was: &str) {
        println!("{}  {was}", if gut { "BESTANDEN" } else { "FEHLER   " });
        self.0 += !gut as usize;
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, dll, spielordner, arbeit] = args.as_slice() else {
        panic!("Aufruf: probelauf <DLL> <Spielordner> <Arbeitsordner>")
    };
    let arbeit = Path::new(arbeit);
    std::fs::create_dir_all(arbeit).expect("Arbeitsordner");
    let kopie = arbeit.join("spurassistent.dll");
    std::fs::copy(dll, &kopie).expect("DLL kopieren");
    std::fs::write(arbeit.join("spurassistent.ini"), "gleich_an = 1\nlautstaerke = 0\naufzeichnung = 1\nknoepfe_melden = 1\n").unwrap();
    std::env::set_var("SPURASSISTENT_SPIELORDNER", spielordner);

    let netz = laden(&Spiel::oeffnen(Path::new(spielordner)).expect("Spiel"), 4).expect("Karte");
    let start = strecke(&netz, 2500.0, |pf, s| {
        (1.0 / 700.0..1.0 / 350.0).contains(&pf.staerkste_kruemmung(s, s + 2500.0))
    });
    let gerade = strecke(&netz, 900.0, |pf, s| pf.staerkste_kruemmung(s, s + 900.0) < 1.0 / 5000.0);
    let kurve = strecke(&netz, 500.0, |pf, s| {
        (0..20).all(|i| (1.0 / 700.0..1.0 / 400.0).contains(&pf.kruemmung(s + 150.0 + 10.0 * i as f64).abs()))
    });
    let mut p = Pruefung(0);

    let weit: Vec<u16> = kopie.to_string_lossy().encode_utf16().chain([0]).collect();
    let modul = unsafe { LoadLibraryW(weit.as_ptr()) };
    p.gilt(!modul.is_null(), "DLL lässt sich laden");
    unsafe {
        umlenken(modul, c"GetAsyncKeyState", taste_unten as *const c_void);
        umlenken(modul, c"GetWindowThreadProcessId", fenster_prozess as *const c_void);
    }
    let adresse = |n: &CStr| unsafe { GetProcAddress(modul, n.as_ptr()) };
    let namen = [c"scs_telemetry_init", c"scs_telemetry_shutdown", c"scs_input_init", c"scs_input_shutdown"];
    p.gilt(namen.iter().all(|n| !adresse(n).is_null()), "alle vier Einstiege des SDK sind da");
    type TInit = unsafe extern "system" fn(u32, *const TelemetrieStart) -> Ergebnis;
    type EInit = unsafe extern "system" fn(u32, *const EingabeStart) -> Ergebnis;
    type Ende = unsafe extern "system" fn();
    let (t_init, e_init, t_ende, e_ende): (TInit, EInit, Ende, Ende) = unsafe {
        (
            std::mem::transmute::<*mut c_void, TInit>(adresse(namen[0])),
            std::mem::transmute::<*mut c_void, EInit>(adresse(namen[2])),
            std::mem::transmute::<*mut c_void, Ende>(adresse(namen[1])),
            std::mem::transmute::<*mut c_void, Ende>(adresse(namen[3])),
        )
    };
    let gemeinsam = |id: &'static CStr| Gemeinsam {
        spiel_name: c"Probelauf".as_ptr(),
        spiel_id: id.as_ptr(),
        spiel_version: 0x0001_0013,
        _fuell: 0,
        log: Some(log),
    };
    let telemetrie = |id| TelemetrieStart { gemeinsam: gemeinsam(id), ereignis_an, ereignis_ab, kanal_an, kanal_ab };
    let eingabe = |id| EingabeStart { gemeinsam: gemeinsam(id), geraet_an };

    unsafe {
        p.gilt(t_init(0x0002_0000, &telemetrie(c"eut2")) == UNSUPPORTED, "fremde SDK-Fassung wird abgelehnt");
        p.gilt(t_init(TELEMETRIE_1_01, &telemetrie(c"ats")) == UNSUPPORTED, "anderes Spiel wird abgelehnt");
        p.gilt(e_init(EINGABE_1_00, &eingabe(c"eut2")) == OK, "Eingabegerät angemeldet");
        let t = Instant::now();
        p.gilt(t_init(TELEMETRIE_1_01, &telemetrie(c"eut2")) == OK, "Telemetrie angemeldet");
        p.gilt(t.elapsed() < Duration::from_millis(100), "Spielstart wird nicht aufgehalten, Karte lädt im Hintergrund");
    }
    let (art, name) = wirt(|w| (w.geraet_art, w.geraet_eingang.clone()));
    p.gilt(art == GERAET_SEMANTISCH && name.contains("steering"), &format!("Gerät lenkt ohne Tastenbelegung: {name}"));

    let lkw = Lkw::normal();
    konfiguration(
        "truck",
        &[
            (c"wheels.count", NIL, Wert::neu(U32, WertInhalt { u32_: 4 })),
            (c"wheel.position", 0, vektor(-lkw.masse.vorderachse)),
            (c"wheel.steerable", 0, schalter(true)),
            (c"wheel.position", 1, vektor(-lkw.masse.vorderachse)),
            (c"wheel.steerable", 1, schalter(true)),
            (c"wheel.position", 2, vektor(-lkw.masse.hinterachse)),
            (c"wheel.steerable", 2, schalter(false)),
            (c"wheel.position", 3, vektor(-lkw.masse.hinterachse)),
            (c"wheel.steerable", 3, schalter(false)),
        ],
    );
    konfiguration("trailer.0", &[(c"hook.position", NIL, vektor(-4.0)), (c"wheel.position", 0, vektor(3.8))]);
    kanal("trailer.connected", NIL, schalter(true));

    let (ort, w) = netz.bogen(start).bei(0.5);
    println!("Strecke: {} bei {:.0}/{:.0}", netz.artname(start), ort.x, ort.z);
    let mut l = Lauf {
        fahrt: Fahrt::neu(lkw, ort, w, 80.0 / 3.6),
        zufall: Zufall(77),
        zeit: 1_000_000,
        hand: 0.0,
        bremse: 0.0,
        blinker: false,
        plugin: 0.0,
        laengstes_bild: Duration::ZERO,
    };
    // Warten, bis die Karte da ist. Solange steht das Spiel in der Pause, es vergeht also keine Fahrzeit.
    let t = Instant::now();
    while !wirt(|w| w.meldungen.iter().any(|m| m.contains("Karte gelesen"))) && t.elapsed() < Duration::from_secs(60) {
        ereignis(EREIGNIS_FRAME_START, &FrameStart::neu(l.zeit) as *const _ as *const c_void);
        ereignis(EREIGNIS_FRAME_END, std::ptr::null());
        assert_eq!(lenkung_holen(), 0.0);
        std::thread::sleep(Duration::from_millis(16));
    }
    p.gilt(t.elapsed() < Duration::from_secs(60), &format!("Karte gelesen nach {:.1} s", t.elapsed().as_secs_f64()));
    ereignis(EREIGNIS_WEITER, std::ptr::null());

    // 100 Sekunden Autobahn
    let messen = |l: &mut Lauf, sekunden: f64| {
        let mut pfad = Pfad::beginnen(&netz, &l.fahrt.ort, l.fahrt.richtung).expect("Spur");
        let mut groesste: f64 = 0.0;
        for i in 0..(sekunden / DT) as usize {
            // Die Person lenkt noch, bis der Assistent übernommen hat, und lässt dann los
            if i > 36 {
                l.hand *= (-DT / 0.15f64).exp();
            }
            l.bild();
            let hinten = l.fahrt.stelle(l.fahrt.lkw.masse.hinterachse);
            pfad.verlaengern(&netz, &hinten, 100.0);
            let g = pfad.lage(&hinten);
            l.fahrt.ort.y = pfad.stuetzpunkte()[(g.s / 2.0) as usize].y;
            groesste = groesste.max(g.links.abs());
        }
        groesste
    };
    let d = messen(&mut l, 100.0);
    p.gilt(d < 0.5, &format!("100 s Autobahn mit der fertigen DLL, größte Abweichung {d:.2} m"));
    p.gilt(l.plugin != 0.0, "DLL lenkt");
    p.gilt(
        l.laengstes_bild < Duration::from_millis(8),
        &format!("längste Rechenzeit in einem Bild: {:.2} ms", l.laengstes_bild.as_secs_f64() * 1000.0),
    );

    // Eingriffe: Zeit, bis die Lenkung der DLL auf null ist
    let still = |l: &mut Lauf| {
        let mut n = 0;
        while l.plugin != 0.0 && n < 600 {
            l.bild();
            n += 1;
        }
        n as f64 * DT
    };
    let versetzen = |l: &mut Lauf, nr: SpurNr| {
        (l.bremse, l.blinker) = (0.0, false);
        let (ort, w) = netz.bogen(nr).bei(0.5);
        l.fahrt = Fahrt::neu(Lkw::normal(), ort, w, 80.0 / 3.6);
        let pf = Pfad::beginnen(&netz, &ort, w).expect("Spur");
        l.hand = l.fahrt.eingefahren(pf.kruemmung(pf.lage(&ort).s));
        messen(l, 7.0)
    };
    versetzen(&mut l, gerade);
    p.gilt(l.plugin != 0.0, "übernimmt nach einem Ortswechsel neu");
    l.blinker = true;
    let t = still(&mut l);
    p.gilt(t < 0.8, &format!("Blinker: Lenkung abgegeben nach {t:.2} s"));
    l.blinker = false;
    let d = messen(&mut l, 6.0);
    p.gilt(l.plugin != 0.0 && d < 0.5, "übernimmt danach von selbst wieder");
    l.bremse = 0.4;
    let t = still(&mut l);
    p.gilt(t < 0.8, &format!("Bremse: Lenkung abgegeben nach {t:.2} s"));
    l.bremse = 0.0;
    let d = messen(&mut l, 6.0);
    p.gilt(l.plugin != 0.0 && d < 0.5, "übernimmt auch danach wieder");

    // Nur gemessen: So wenig Zeit bleibt, wenn er in einer Kurve abgibt und niemand lenkt
    // Ohne Lenkeinschlag mitten in der Kurve: Der LKW fährt gerade hinaus. Übernehmen käme zu spät.
    let (ort, w) = netz.bogen(kurve).bei(0.5);
    l.fahrt = Fahrt::neu(Lkw::normal(), ort, w, 80.0 / 3.6);
    let gelenkt = (0..180).filter(|_| { l.bild(); l.plugin != 0.0 }).count();
    p.gilt(gelenkt == 0, "übernimmt nicht, während der LKW aus der Kurve fährt");
    let d = versetzen(&mut l, kurve);
    p.gilt(l.plugin != 0.0 && d < 0.5, &format!("übernimmt in einer Kurve, in der die Person lenkt, größte Abweichung {d:.2} m"));
    let d = messen(&mut l, 1.5);
    p.gilt(l.plugin != 0.0 && d < 0.3, &format!("hält danach die Kurve, größte Abweichung {d:.2} m"));
    let mut pfad = Pfad::beginnen(&netz, &l.fahrt.ort, l.fahrt.richtung).expect("Spur");
    let radius = 1.0 / pfad.kruemmung(pfad.lage(&l.fahrt.ort).s).abs();
    l.blinker = true;
    let mut n = 0;
    while n < 600 && pfad.lage(&l.fahrt.ort).links.abs() < 1.0 {
        l.bild();
        pfad.verlaengern(&netz, &l.fahrt.ort, 100.0);
        n += 1;
    }
    println!("GEMESSEN   Blinker in einer Kurve mit {radius:.0} m Radius, niemand lenkt: Räder nach {:.1} s an der Linie", n as f64 * DT);

    versetzen(&mut l, gerade);
    p.gilt(l.plugin != 0.0, "übernimmt auf gerader Strecke wieder");
    l.hand = 0.06;
    let t = still(&mut l);
    p.gilt(t < 0.8, &format!("Lenkrad: Lenkung abgegeben nach {t:.2} s"));

    // Tasten: Jeder Schritt nennt die gehaltenen Tasten, ob das Spiel vorn ist, und für wie viele Bilder das gilt
    versetzen(&mut l, gerade);
    let geschaltet = || wirt(|w| w.meldungen.iter().filter(|m| m.contains("geschaltet")).count());
    let druecken = |l: &mut Lauf, folge: &[(&[i32], bool, usize)]| {
        let vorher = geschaltet();
        for &(tasten, vorn, bilder) in folge.iter().chain([&(&[][..], true, 3)]) {
            *TASTEN.lock().unwrap() = tasten.to_vec();
            IM_SPIEL.store(vorn, Relaxed);
            (0..bilder).for_each(|_| l.bild());
        }
        geschaltet() - vorher
    };
    for (name, zusatz) in [("Strg", STRG), ("Alt", ALT), ("Umschalt", UMSCHALT), ("Windows", WINDOWS)] {
        let n = druecken(&mut l, &[(&[zusatz], true, 5), (&[zusatz, F8], true, 8), (&[F8], true, 8)]);
        p.gilt(n == 0, &format!("{name}+F8, {name} zuerst losgelassen: schaltet nicht um"));
    }
    let n = druecken(&mut l, &[(&[STRG], true, 5), (&[STRG, F8], true, 8), (&[STRG], true, 5)]);
    p.gilt(n == 0, "Strg+F8, F8 zuerst losgelassen: schaltet nicht um");
    let n = druecken(&mut l, &[(&[], false, 5), (&[F8], false, 8), (&[F8], true, 8)]);
    p.gilt(n == 0, "F8 beim Zurückwechseln ins Spiel gehalten: schaltet nicht um");
    *TASTEN.lock().unwrap() = vec![F8];
    std::thread::sleep(Duration::from_millis(600));
    let n = druecken(&mut l, &[(&[F8], true, 8)]);
    p.gilt(n == 0, "dasselbe, wenn das Spiel im Hintergrund keine Bilder zeichnet");
    p.gilt(l.plugin != 0.0, "lenkt bei alldem weiter");
    let n = druecken(&mut l, &[(&[F8], true, 60)]);
    p.gilt(n == 1 && l.plugin == 0.0, "F8 allein schaltet aus, auch lange gehalten nur einmal");
    let n = druecken(&mut l, &[(&[F8], true, 4), (&[], true, 60)]);
    p.gilt(n == 1 && l.plugin != 0.0, "F8 noch einmal schaltet wieder ein");

    // Pause mitten im Lenken
    versetzen(&mut l, gerade);
    p.gilt(l.plugin != 0.0, "lenkt wieder, bevor die Pause kommt");
    ereignis(EREIGNIS_PAUSE, std::ptr::null());
    p.gilt(lenkung_holen() == 0.0, "Pause: Lenkung sofort auf null");

    unsafe {
        e_ende();
        t_ende();
        p.gilt(t_init(TELEMETRIE_1_01, &telemetrie(c"eut2")) == OK, "lässt sich im laufenden Spiel neu starten");
        // Die Vorgabe gleich_an schaltet einmal ein, die gehaltene Taste darf nicht gleich wieder ausschalten
        let n = druecken(&mut l, &[(&[F8], true, 8)]);
        p.gilt(n == 1, "F8 beim Start schon gehalten: schaltet nicht um");
        t_ende();
        std::fs::write(arbeit.join("spurassistent.ini"), "taste = Strg+F8\nlautstaerke = 0\n").unwrap();
        t_init(TELEMETRIE_1_01, &telemetrie(c"eut2"));
        let allein = druecken(&mut l, &[(&[], true, 3), (&[F8], true, 8)]);
        let mit_strg = druecken(&mut l, &[(&[STRG], true, 3), (&[STRG, F8], true, 8), (&[F8], true, 8)]);
        p.gilt((allein, mit_strg) == (0, 1), "Strg+F8 als eigene Taste eingestellt: schaltet nur mit Strg");
        t_ende();
        p.gilt(FreeLibrary(modul) != 0, "DLL sauber entladen");
    }
    let csv = std::fs::read_to_string(arbeit.join("spurassistent_fahrt.csv")).unwrap_or_default();
    p.gilt(csv.lines().count() > 500, &format!("Aufzeichnung geschrieben, {} Zeilen", csv.lines().count()));
    println!("\n{}", if p.0 == 0 { "Alles bestanden".into() } else { format!("{} Fehler", p.0) });
    std::process::exit(p.0.min(1) as i32);
}
