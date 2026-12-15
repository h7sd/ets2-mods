//! Testet den Assistenten ohne Spiel: ein nachgebildeter LKW mit Auflieger fährt
//! auf den echten Straßen aus den Kartendateien.
//!
//! Aufruf: simulation <Spielordner> <Ausgabeordner> [Zahl der Zufallsfahrten]

use spurassistent::archiv::Spiel;
use spurassistent::fahrmodell::{Fahrt, Lkw, Zufall, DT};
use spurassistent::karte::{laden, norm, Netz, Punkt, SpurNr};
use spurassistent::regler::{Assistent, Einstellungen, Ereignis, Grund, Zustand};
use spurassistent::spur::{Pfad, PfadEnde};
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

const FUEHLBAR: f64 = 2.0 / 450.0;

/// Abstand eines Punkts zur echten, ungeglätteten Spurmitte aus der Karte, links positiv
fn abweichung(netz: &Netz, nr: SpurNr, p: &Punkt) -> Option<f64> {
    let b = netz.bogen(nr);
    let (t, d) = b.naechster(p);
    if t <= 0.0 || t >= 1.0 {
        return None;
    }
    let (q, w) = b.bei(t);
    let links = -(p.x - q.x) * w.cos() + (p.z - q.z) * w.sin();
    Some(d.copysign(links))
}

#[derive(Default, Clone)]
struct Werte(Vec<f64>);

impl Werte {
    fn anteil(&mut self, p: f64) -> f64 {
        if self.0.is_empty() {
            return f64::NAN;
        }
        self.0.sort_by(f64::total_cmp);
        self.0[((self.0.len() - 1) as f64 * p) as usize]
    }
}

struct Ergebnis {
    meter: f64,
    mitte: Werte,
    heck: Werte,
    querruck: Werte,
    /// Nulldurchgänge der Lenkbewegung je Minute, Maß für Pendeln
    pendeln: f64,
    ende: Option<Grund>,
    vorwarnung: f64,
    verlauf: String,
}

/// Was im echten Spiel anders sein könnte als gedacht
#[derive(Clone, Copy, PartialEq)]
enum Stoerung {
    Keine,
    /// Die Kraftrückmeldung dreht das losgelassene Lenkrad um diesen Anteil mit
    LenkradWandert(f64),
    /// Das Spiel meldet in der Lenkeingabe nur das Lenkrad, nicht den Assistenten
    AnteilNichtGemeldet,
    /// Das Spiel liest die Eingabe unregelmäßig, im Mittel nur bei diesem Anteil der Telemetriebilder.
    /// Laut SDK kommt die Telemetrie je Rechenschritt der Physik, die Eingabe wird je gezeichnetem Bild gelesen.
    Takt(f64),
    /// Das Spiel übernimmt die Lenkung des Assistenten gar nicht
    LenkungIgnoriert,
}

struct Plan {
    stoerung: Stoerung,
    dt: f64,
    lkw: Lkw,
    ein: Einstellungen,
    hoechst: f64,
    quer_grenze: f64,
    versatz: f64,
    schraeg: f64,
    weite: f64,
    protokoll: bool,
    laut: bool,
}

impl Plan {
    fn neu(hoechst_kmh: f64, weite: f64) -> Self {
        Plan {
            stoerung: Stoerung::Keine,
            dt: DT,
            lkw: Lkw::normal(),
            ein: Einstellungen::default(),
            hoechst: hoechst_kmh / 3.6,
            quer_grenze: 2.0,
            versatz: 0.0,
            schraeg: 0.0,
            weite,
            protokoll: false,
            laut: false,
        }
    }
}

/// Fährt ab der Mitte der angegebenen Spur los, bis der Assistent abgibt oder die Strecke geschafft ist.
fn fahren(netz: &Netz, start: SpurNr, ab: f64, plan: &Plan, z: &mut Zufall) -> Option<Ergebnis> {
    let (p, w) = netz.bogen(start).bei(ab);
    let (vorab, k0) = {
        let mut q = Pfad::beginnen(netz, &p, w)?;
        q.verlaengern(netz, &p, 150.0);
        let s = q.lage(&p).s;
        (q.staerkste_kruemmung(s, s + 60.0), q.kruemmung(s))
    };
    let v0 = plan.hoechst.min((plan.quer_grenze / vorab.max(1e-5)).sqrt()).max(7.0);
    let quer = Punkt { x: p.x - w.cos() * plan.versatz, y: p.y, z: p.z + w.sin() * plan.versatz };
    let mut f = Fahrt::neu(plan.lkw, quer, norm(w + plan.schraeg), v0);
    let dt = plan.dt;
    f.dt = dt;
    let mut a = Assistent::neu(plan.ein.clone());
    a.masse = plan.lkw.masse;
    a.umschalten();
    let mut e = Ergebnis {
        meter: 0.0,
        mitte: Werte::default(),
        heck: Werte::default(),
        querruck: Werte::default(),
        pendeln: 0.0,
        ende: None,
        vorwarnung: 0.0,
        verlauf: String::from("zeit_s,meter,kmh,x,z,abweichung_mitte_m,abweichung_heck_m,lenkung,radius_m\n"),
    };
    let (mut lenkung, mut zeit, mut lenkt_seit) = (0.0, 0.0, 0.0);
    // So lenkt die Person beim Einschalten: passend zur Kurve, in der sie gerade fährt
    let mut hand = f.eingefahren(k0);
    let (mut alt_gier, mut vorzeichen, mut wechsel) = (0.0, 0.0f64, 0);
    let mut umkehr: f64 = 0.0;
    let mut gewarnt_bei = None;
    let mut bremse = 0.0;
    let mut rueckmeldung: VecDeque<f64> = VecDeque::new();
    // Was das Spiel gerade als Lenkung des Assistenten kennt
    let (mut an, mut phase) = (0.0, 0.0);
    let mut spuren: VecDeque<SpurNr> = VecDeque::new();
    while e.meter < plan.weite && zeit < 1200.0 {
        // Die Person hält die Kurve noch, bis der Assistent übernimmt, und lässt dann das Lenkrad los
        if lenkt_seit > 0.3 && !(matches!(plan.stoerung, Stoerung::LenkradWandert(_)) && lenkt_seit > 1.5) {
            hand *= (-dt / 0.15f64).exp();
        }
        if let (Stoerung::LenkradWandert(teil), true) = (plan.stoerung, lenkt_seit > 1.5) {
            hand += (teil * lenkung - hand) * (dt / 0.8);
        }
        let gemeldet = if plan.stoerung == Stoerung::AnteilNichtGemeldet { 0.0 } else { an };
        // Auch die Rückmeldung kommt erst ein paar Bilder später
        rueckmeldung.push_back(gemeldet);
        let gemeldet = if rueckmeldung.len() > plan.lkw.verzug { rueckmeldung.pop_front().unwrap() } else { 0.0 };
        let mut m = f.messung(gemeldet + hand, z);
        m.bremse = bremse;
        let aus = a.schritt(&m, netz);
        lenkung = aus.lenkung;
        match plan.stoerung {
            Stoerung::LenkungIgnoriert => {}
            Stoerung::Takt(teil) => {
                phase += teil * z.zwischen(0.5, 1.5);
                if phase >= 1.0 {
                    phase -= 1.0;
                    an = lenkung;
                }
            }
            _ => an = lenkung,
        }
        if plan.laut && (zeit / dt).round() as u64 % 15 == 0 || plan.laut && aus.ereignis.is_some() {
            let l = aus.lage.unwrap_or_default();
            let k = a.pfad().map_or(0.0, |p| p.kruemmung(l.s));
            println!("{zeit:6.2} {:5.1}km/h links {:6.2} schief {:6.3} rest {:5.0} k {:8.5} u {:7.4} gelernt {:.2?} person {:.3} {:?} {}", f.tempo * 3.6, l.links, norm(m.richtung - l.richtung), l.rest, k, lenkung, a.gelernt(), a.person(), aus.ereignis, a.pfad().map_or("", |p| netz.artname(p.spur())));
        }
        match aus.ereignis {
            Some(Ereignis::Vorwarnung(_)) => gewarnt_bei = Some(zeit),
            Some(Ereignis::Abgegeben(g) | Ereignis::Ausgeschaltet(g)) => {
                e.ende = Some(g);
                e.vorwarnung = gewarnt_bei.map_or(0.0, |w| zeit - w);
                break;
            }
            _ => {}
        }
        // Der Fahrer regelt nur das Tempo, meist ohne Bremspedal. Reicht das vor einer engen Kurve nicht, bremst er.
        let mut soll = plan.hoechst;
        let mut radius = f64::INFINITY;
        if let (Some(pfad), Some(l)) = (a.pfad(), aus.lage) {
            for i in 0..12 {
                let weg = i as f64 * 10.0;
                let k = pfad.staerkste_kruemmung(l.s + weg, l.s + weg + 10.0).max(1e-6);
                soll = soll.min(((plan.quer_grenze / k) + 2.0 * 1.0 * weg).sqrt());
            }
            radius = 1.0 / pfad.kruemmung(l.s).abs().max(1e-6);
            let nr = pfad.spur();
            if spuren.back() != Some(&nr) {
                spuren.push_back(nr);
                if spuren.len() > 6 {
                    spuren.pop_front();
                }
            }
        }
        bremse = if f.tempo > soll + 4.0 { 0.3 } else { 0.0 };
        f.schritt(an + hand, (soll - f.tempo).clamp(-1.0, 0.5));
        // Höhe folgt der Straße
        if let Some((nr, _)) = spuren.back().map(|&n| (n, ())) {
            let b = netz.bogen(nr);
            f.ort.y = b.bei(b.naechster(&f.ort).0).0.y;
        }
        zeit += dt;
        if aus.zustand == Zustand::Lenkt {
            e.meter += f.tempo * dt;
            lenkt_seit += dt;
        } else if zeit > 5.0 {
            return None; // dort ließ sich gar nicht erst einschalten
        }
        // Einschwingen nach dem Einschalten zählt nicht zur Abweichung, außer es war mittig
        if lenkt_seit > if plan.versatz == 0.0 && plan.schraeg == 0.0 { 1.5 } else { 6.0 } {
            let mitte = f.stelle((f.lkw.masse.vorderachse + f.lkw.masse.hinterachse) * 0.5);
            // Weiter als 5 m entfernt heißt: Dieses Stück gehört zu einer anderen Stelle der Strecke
            let dichteste = |p: &Punkt| {
                spuren
                    .iter()
                    .filter_map(|&n| abweichung(netz, n, p))
                    .filter(|d| d.abs() < 5.0)
                    .min_by(|a, b| a.abs().total_cmp(&b.abs()))
            };
            let dm = dichteste(&mitte);
            let dh = f.heck().and_then(|h| dichteste(&h));
            if let Some(d) = dm {
                e.mitte.0.push(d.abs());
            }
            if let Some(d) = dh {
                e.heck.0.push(d.abs());
            }
            e.querruck.0.push(((f.gier - alt_gier) * f.tempo / dt).abs());
            // Pendeln: Umkehrpunkte der Lenkung, zwischen denen mindestens 2 Grad Lenkraddrehung liegen (900-Grad-Rad)
            if (lenkung - umkehr) * vorzeichen > 0.0 || vorzeichen == 0.0 {
                if vorzeichen == 0.0 && (lenkung - umkehr).abs() > FUEHLBAR {
                    vorzeichen = (lenkung - umkehr).signum();
                }
                if vorzeichen != 0.0 {
                    umkehr = lenkung;
                }
            } else if (lenkung - umkehr).abs() > FUEHLBAR {
                wechsel += 1;
                vorzeichen = -vorzeichen;
                umkehr = lenkung;
            }
            if plan.protokoll && (zeit / dt).round() as u64 % 6 == 0 {
                let _ = writeln!(
                    e.verlauf,
                    "{:.2},{:.1},{:.1},{:.2},{:.2},{:.3},{:.3},{:.4},{:.0}",
                    zeit,
                    e.meter,
                    f.tempo * 3.6,
                    mitte.x,
                    mitte.z,
                    dm.unwrap_or(f64::NAN),
                    dh.unwrap_or(f64::NAN),
                    lenkung,
                    radius.min(99999.0)
                );
            }
        }
        alt_gier = f.gier;
    }
    e.pendeln = wechsel as f64 / (lenkt_seit / 60.0).max(0.05);
    Some(e)
}

struct Merkmale {
    radius: f64,
    laenge: f64,
    ende: PfadEnde,
}

fn merkmale(netz: &Netz, nr: SpurNr, weite: f64) -> Option<Merkmale> {
    let (p, w) = netz.bogen(nr).bei(0.5);
    let mut pfad = Pfad::beginnen(netz, &p, w)?;
    pfad.verlaengern(netz, &p, weite);
    let l = pfad.lage(&p);
    let k = pfad.staerkste_kruemmung(l.s, l.s + l.rest.min(weite));
    Some(Merkmale { radius: 1.0 / k.max(1e-6), laenge: l.rest, ende: pfad.ende })
}

fn zufallsspur(netz: &Netz, z: &mut Zufall, passt: &dyn Fn(&str, usize) -> bool) -> SpurNr {
    loop {
        let stueck = (z.naechste() * netz.strassen.len() as f64) as u32;
        let art = &netz.arten[netz.strassen[stueck as usize].art as usize];
        let unter = (z.naechste() * art.spuren.len() as f64) as u16;
        let nr = SpurNr { stueck, unter };
        if passt(&art.name, netz.spuren_gleiche_richtung(nr)) {
            return nr;
        }
    }
}

fn autobahn(name: &str, spuren: usize) -> bool {
    (name.contains(" hw ") || name.contains("highway") || name.contains("motorway")) && spuren >= 2 && !name.contains("exit")
}

fn landstrasse(name: &str, spuren: usize) -> bool {
    spuren == 1 && (name.contains("road 1") || name.contains("1-1")) && !name.contains("one way") && !name.contains("invis")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let spielordner = args.get(1).expect("Spielordner fehlt");
    let ausgabe = Path::new(args.get(2).expect("Ausgabeordner fehlt"));
    let zahl: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(400);
    std::fs::create_dir_all(ausgabe).expect("Ausgabeordner anlegen");

    let t = Instant::now();
    let spiel = Spiel::oeffnen(Path::new(spielordner)).expect("Spielarchive öffnen");
    let netz = laden(&spiel, 4).expect("Karte lesen");
    println!("Karte: {} ({:.1} s)", netz.bericht, t.elapsed().as_secs_f64());
    let mut z = Zufall(0x5eed_1234_abcd_0001);
    let mut bericht = String::from(
        "| Strecke | Meter | km/h | engster Radius | Mitte typisch | Mitte 99 % | Mitte größte | Auflieger 99 % | Pendeln/min | Ende |\n|---|---|---|---|---|---|---|---|---|---|\n",
    );

    // Ausgesuchte Strecken
    type Auswahl<'a> = (&'a str, &'a str, f64, f64, &'a dyn Fn(&str, usize) -> bool, &'a dyn Fn(&Merkmale) -> bool);
    let strecken: [Auswahl; 6] = [
        ("Autobahn gerade", "autobahn_gerade", 85.0, 1500.0, &autobahn, &|m| m.radius > 4000.0 && m.laenge > 800.0),
        ("Autobahnkurve", "autobahnkurve", 85.0, 1500.0, &autobahn, &|m| (250.0..600.0).contains(&m.radius) && m.laenge > 500.0),
        ("Landstraße kurvig", "landstrasse", 70.0, 1500.0, &landstrasse, &|m| (90.0..180.0).contains(&m.radius) && m.laenge > 500.0),
        ("Landstraße eng", "landstrasse_eng", 60.0, 900.0, &landstrasse, &|m| (28.0..50.0).contains(&m.radius) && m.laenge > 400.0),
        ("Serpentine", "serpentine", 50.0, 700.0, &landstrasse, &|m| (14.0..24.0).contains(&m.radius) && m.laenge > 300.0),
        ("Kreuzung (Abschaltfall)", "kreuzung", 60.0, 1500.0, &landstrasse, &|m| m.ende == PfadEnde::Kreuzung && (120.0..350.0).contains(&m.laenge)),
    ];
    for (name, datei, kmh, weite, art, form) in strecken {
        let mut gefunden = 0;
        for _ in 0..400_000 {
            let nr = zufallsspur(&netz, &mut z, art);
            let Some(m) = merkmale(&netz, nr, 800.0) else { continue };
            if !form(&m) {
                continue;
            }
            let mut plan = Plan::neu(kmh, weite);
            plan.protokoll = true;
            let Some(mut e) = fahren(&netz, nr, 0.5, &plan, &mut z) else { continue };
            if e.meter < 100.0 || (e.meter < weite * 0.6 && datei != "kreuzung") {
                continue;
            }
            gefunden += 1;
            let _ = writeln!(
                bericht,
                "| {name} {gefunden} ({}) | {:.0} | {kmh:.0} | {:.0} m | {:.2} m | {:.2} m | {:.2} m | {:.2} m | {:.1} | {} |",
                netz.artname(nr),
                e.meter,
                m.radius,
                e.mitte.anteil(0.5),
                e.mitte.anteil(0.99),
                e.mitte.anteil(1.0),
                e.heck.anteil(0.99),
                e.pendeln,
                e.ende.map_or("durchgefahren".into(), |g| format!("{} (Vorwarnung {:.1} s vorher)", g.text(), e.vorwarnung)),
            );
            std::fs::write(ausgabe.join(format!("{datei}_{gefunden}.csv")), &e.verlauf).expect("CSV schreiben");
            if gefunden == 3 {
                break;
            }
        }
        if gefunden == 0 {
            let _ = writeln!(bericht, "| {name} | keine passende Strecke gefunden | | | | | | | | |");
        }
    }

    let mut laut: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
    // Viele Zufallsfahrten mit zufälligen LKW, Seitenwind und schiefem Start
    let _ = writeln!(bericht, "\n## Zufallsfahrten\n");
    for (name, art, kmh) in [
        ("Autobahn", &autobahn as &dyn Fn(&str, usize) -> bool, 88.0),
        ("Landstraße", &landstrasse, 70.0),
    ] {
        let (mut mitte, mut heck, mut ruck, mut pendeln) = (Werte::default(), Werte::default(), Werte::default(), Werte::default());
        let (mut km, mut fahrten, mut nicht) = (0.0, 0, 0);
        let mut enden: BTreeMap<String, usize> = BTreeMap::new();
        let mut schlimmste: Vec<(f64, String)> = Vec::new();
        let mut ueber = 0;
        while fahrten < zahl {
            let nr = zufallsspur(&netz, &mut z, art);
            let mut plan = Plan::neu(kmh, 2500.0);
            plan.lkw = Lkw::zufaellig(&mut z);
            plan.versatz = z.zwischen(-0.7, 0.7);
            plan.schraeg = z.zwischen(-0.03, 0.03);
            let saat = z.0;
            let Some(mut e) = fahren(&netz, nr, 0.5, &plan, &mut z) else {
                nicht += 1;
                if nicht > zahl * 20 {
                    break;
                }
                continue;
            };
            fahrten += 1;
            if (matches!(e.ende, Some(Grund::SpurVerlassen | Grund::Lenken)) || e.mitte.anteil(1.0) > 1.0) && laut > 0 {
                laut -= 1;
                println!("\n== {name} einschlag {:.2} schlupf {:.4}/{:.4} verzug {} traeg {:.2} radstand {:.1}", plan.lkw.einschlag, plan.lkw.schlupf_vorn, plan.lkw.schlupf_hinten, plan.lkw.verzug, plan.lkw.traeg, plan.lkw.masse.radstand());
                plan.laut = true;
                fahren(&netz, nr, 0.5, &plan, &mut Zufall(saat));
            }
            km += e.meter / 1000.0;
            let groesste = e.mitte.anteil(1.0);
            if groesste > 1.0 {
                ueber += 1;
            }
            let p = netz.bogen(nr).bei(0.5).0;
            schlimmste.push((if groesste.is_nan() { 0.0 } else { groesste }, format!("{} bei {:.0}/{:.0}", netz.artname(nr), p.x, p.z)));
            pendeln.0.push(e.pendeln);
            *enden.entry(e.ende.map_or("Strecke geschafft".into(), |g| g.text().to_string())).or_default() += 1;
            mitte.0.append(&mut e.mitte.0);
            heck.0.append(&mut e.heck.0);
            ruck.0.append(&mut e.querruck.0);
        }
        let _ = writeln!(
            bericht,
            "**{name}:** {fahrten} Fahrten, {km:.0} km. Abweichung der Zugmaschine von der Spurmitte: typisch {:.2} m, 95 % unter {:.2} m, 99 % unter {:.2} m, 99,9 % unter {:.2} m, größte {:.2} m. \
             Auflieger: 99 % unter {:.2} m. Fahrten mit mehr als 1 m Abweichung: {ueber}. Querruck 99 %: {:.1} m/s³. Lenkwechsel je Minute typisch {:.1}, 95 % unter {:.1}.\n",
            mitte.anteil(0.5),
            mitte.anteil(0.95),
            mitte.anteil(0.99),
            mitte.anteil(0.999),
            mitte.anteil(1.0),
            heck.anteil(0.99),
            ruck.anteil(0.99),
            pendeln.anteil(0.5),
            pendeln.anteil(0.95),
        );
        for (g, n) in &enden {
            let _ = writeln!(bericht, "- {n} × {g}");
        }
        schlimmste.sort_by(|a, b| b.0.total_cmp(&a.0));
        let _ = writeln!(bericht, "- größte Abweichungen: {}\n", schlimmste.iter().take(6).map(|s| format!("{:.2} m {}", s.0, s.1)).collect::<Vec<_>>().join("; "));
    }

    // Störfälle
    let _ = writeln!(bericht, "## Störfälle\n\nJe {n} Fahrten auf Autobahnen und Landstraßen.\n", n = zahl / 5);
    let _ = writeln!(bericht, "| Fall | km | Mitte 99 % | Mitte größte | Lenkwechsel/min | Ende |\n|---|---|---|---|---|---|");
    let faelle: [(&str, Stoerung, f64, f64); 11] = [
        ("30 Bilder je Sekunde", Stoerung::Keine, 1.0 / 30.0, 1.0),
        ("144 Bilder je Sekunde", Stoerung::Keine, 1.0 / 144.0, 1.0),
        ("Eingabe nur bei jedem 2. Rechenschritt", Stoerung::Takt(0.5), DT, 1.0),
        ("Eingabe nur bei jedem 4. Rechenschritt", Stoerung::Takt(0.25), DT, 1.0),
        ("Einstellung weich (0,7)", Stoerung::Keine, DT, 0.7),
        ("Einstellung straff (1,3)", Stoerung::Keine, DT, 1.3),
        ("Lenkrad dreht 30 % mit", Stoerung::LenkradWandert(0.3), DT, 1.0),
        ("Lenkrad dreht 30 % dagegen", Stoerung::LenkradWandert(-0.3), DT, 1.0),
        ("Lenkrad dreht ganz mit", Stoerung::LenkradWandert(1.0), DT, 1.0),
        ("Spiel meldet Anteil nicht", Stoerung::AnteilNichtGemeldet, DT, 1.0),
        ("Spiel ignoriert die Lenkung", Stoerung::LenkungIgnoriert, DT, 1.0),
    ];
    for (name, stoerung, dt, straffheit) in faelle {
        let (mut mitte, mut pendeln, mut km) = (Werte::default(), Werte::default(), 0.0);
        let mut enden: BTreeMap<&str, usize> = BTreeMap::new();
        for (art, kmh) in [(&autobahn as &dyn Fn(&str, usize) -> bool, 88.0), (&landstrasse, 70.0)] {
            let (mut n, mut versuche) = (0, 0);
            while n < zahl / 5 && versuche < zahl * 20 {
                versuche += 1;
                let nr = zufallsspur(&netz, &mut z, art);
                let mut plan = Plan::neu(kmh, 2000.0);
                plan.lkw = Lkw::zufaellig(&mut z);
                (plan.stoerung, plan.dt, plan.ein.straffheit) = (stoerung, dt, straffheit);
                let Some(mut e) = fahren(&netz, nr, 0.5, &plan, &mut z) else { continue };
                n += 1;
                km += e.meter / 1000.0;
                mitte.0.append(&mut e.mitte.0);
                pendeln.0.push(e.pendeln);
                *enden.entry(e.ende.map_or("Strecke geschafft", |g| g.text())).or_default() += 1;
            }
        }
        let enden: Vec<String> = enden.iter().map(|(g, n)| format!("{n} × {g}")).collect();
        let _ = writeln!(
            bericht,
            "| {name} | {km:.0} | {:.2} m | {:.2} m | {:.1} | {} |",
            mitte.anteil(0.99),
            mitte.anteil(1.0),
            pendeln.anteil(0.5),
            enden.join(", ")
        );
    }

    println!("{bericht}\nfertig nach {:.0} s", t.elapsed().as_secs_f64());
    std::fs::write(ausgabe.join("ergebnis.md"), format!("# Simulation\n\nKarte: {}\n\n{bericht}", netz.bericht)).expect("Bericht schreiben");
}
