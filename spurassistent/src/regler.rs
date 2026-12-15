//! Der eigentliche Assistent: entscheidet, wann gelenkt wird, und wie stark.
//!
//! Lenkwerte zählen hier wie in der Telemetrie: -1 bis 1, positiv heißt links.

use crate::karte::{norm, winkel, Netz, Punkt};
use crate::spur::{Lage, Pfad, PfadEnde};
use std::collections::VecDeque;

/// So viele Bilder darf das Spiel höchstens brauchen, bis eine gesendete Lenkung in der Telemetrie ankommt
const VERZUG_MAX: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Einstellungen {
    /// 1.0 ist normal, kleiner lenkt weicher, größer straffer
    pub straffheit: f64,
    /// Meter rechts der Spurmitte, negativ ist links
    pub versatz: f64,
    /// In Kurven etwas nach außen fahren, damit der Auflieger in der Spur bleibt
    pub kurvenausgleich: bool,
    /// Nach Blinken, Bremsen oder eigenem Lenken von selbst wieder übernehmen
    pub automatisch_weiter: bool,
    pub ab_kmh: f64,
    /// 1.0 ist normal, größer braucht mehr Kraft am Lenkrad zum Übernehmen
    pub uebernahme: f64,
    pub bremse_gibt_ab: bool,
    pub blinker_gibt_ab: bool,
}

impl Default for Einstellungen {
    fn default() -> Self {
        Einstellungen {
            straffheit: 1.0,
            versatz: 0.0,
            kurvenausgleich: true,
            automatisch_weiter: true,
            ab_kmh: 20.0,
            uebernahme: 1.0,
            bremse_gibt_ab: true,
            blinker_gibt_ab: true,
        }
    }
}

/// Was die Telemetrie in einem Rechenschritt liefert
#[derive(Clone, Copy, Debug, Default)]
pub struct Messung {
    pub dt: f64,
    /// Ursprung des LKW in der Welt
    pub ort: Punkt,
    /// Bogenmaß, gegen den Uhrzeigersinn ab Norden
    pub richtung: f64,
    pub tempo: f64,
    /// Bogenmaß je Sekunde, links positiv
    pub gierrate: f64,
    /// Summe aller Lenkeingaben, also Person plus Assistent
    pub lenkung_eingang: f64,
    pub lenkung_wirksam: f64,
    /// Einschlag der Vorderräder, Bogenmaß, links positiv
    pub radwinkel: f64,
    pub bremse: f64,
    pub blinker: bool,
}

/// Maße des LKW aus der Konfiguration des Spiels
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Masse {
    /// Meter vor dem Ursprung
    pub vorderachse: f64,
    pub hinterachse: f64,
    /// Königszapfen bis Mitte der Aufliegerachsen, 0 ohne Auflieger
    pub auflieger: f64,
}

impl Default for Masse {
    fn default() -> Self {
        Masse { vorderachse: 1.5, hinterachse: -2.3, auflieger: 0.0 }
    }
}

impl Masse {
    pub fn radstand(&self) -> f64 {
        (self.vorderachse - self.hinterachse).clamp(2.5, 8.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grund {
    Taste,
    Lenken,
    Blinker,
    Bremse,
    Kreuzung,
    KarteZuEnde,
    KeineSpur,
    ZuLangsam,
    Rueckwaerts,
    SpurVerlassen,
    LenkungOhneWirkung,
    Pause,
    Versetzt,
}

impl Grund {
    pub fn text(self) -> &'static str {
        match self {
            Grund::Taste => "Taste gedrückt",
            Grund::Lenken => "du lenkst selbst",
            Grund::Blinker => "Blinker an",
            Grund::Bremse => "du bremst",
            Grund::Kreuzung => "Kreuzung oder Abzweigung voraus",
            Grund::KarteZuEnde => "Fahrspur endet in der Karte",
            Grund::KeineSpur => "keine sichere Fahrspur",
            Grund::ZuLangsam => "zu langsam",
            Grund::Rueckwaerts => "Rückwärtsfahrt",
            Grund::SpurVerlassen => "zu weit neben der Spurmitte",
            Grund::LenkungOhneWirkung => "das Spiel übernimmt die Lenkung nicht",
            Grund::Pause => "Spiel pausiert",
            Grund::Versetzt => "LKW wurde versetzt",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zustand {
    Aus,
    /// Eingeschaltet, wartet auf eine sichere Spur
    Bereit,
    Lenkt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ereignis {
    Eingeschaltet,
    Ausgeschaltet(Grund),
    Uebernommen,
    Abgegeben(Grund),
    /// Gleich wird abgegeben
    Vorwarnung(Grund),
    ZuSchnell,
}

#[derive(Clone, Copy, Debug)]
pub struct Ausgabe {
    /// Lenkanteil des Assistenten, links positiv
    pub lenkung: f64,
    pub zustand: Zustand,
    pub lage: Option<Lage>,
    pub ereignis: Option<Ereignis>,
}

/// Lernt beim Fahren, wie der LKW auf Lenkung reagiert
#[derive(Clone, Copy, Debug)]
struct Gelernt {
    /// Radeinschlag je Lenkeingabe
    uu: f64,
    uw: f64,
    /// Untersteuern: nötiger Mehreinschlag je (m/s)²
    aa: f64,
    ab: f64,
    /// Eingabe, so verzögert wie die Räder folgen
    eingabe: f64,
}

impl Gelernt {
    fn neu() -> Self {
        // Startwerte wirken wie einige Sekunden Messung und verblassen dann
        Gelernt { uu: 4e-5, uw: 4e-5 * 0.6, aa: 4e5, ab: 4e5 * 0.0008, eingabe: 0.0 }
    }

    fn einschlag(&self) -> f64 {
        (self.uw / self.uu).clamp(0.2, 1.3)
    }

    fn untersteuern(&self) -> f64 {
        (self.ab / self.aa).clamp(0.0, 0.004)
    }

    /// ehlt ist der eigene Lenkanteil, falls das Spiel ihn in der Eingabe nicht mitmeldet
    fn lernen(&mut self, m: &Messung, radstand: f64, fehlt: f64) {
        self.eingabe += (m.lenkung_eingang + fehlt - self.eingabe) * (1.0 - (-m.dt / 0.12).exp());
        let u = self.eingabe;
        if u.abs() > 0.004 && m.radwinkel.is_finite() && m.radwinkel * u > 0.0 {
            let v = (-m.dt / 20.0).exp();
            self.uu = self.uu * v + u * u * m.dt;
            self.uw = self.uw * v + u * m.radwinkel * m.dt;
            // Auf langen Geraden nicht ganz vergessen, was vorher gelernt wurde
            if self.uu < 4e-5 {
                self.uw *= 4e-5 / self.uu;
                self.uu = 4e-5;
            }
        }
        if m.tempo > 8.0 && m.radwinkel.abs() > 0.004 && m.gierrate * m.radwinkel > 0.0 {
            let kruemmung = m.gierrate / m.tempo;
            let mehr = (m.radwinkel / (radstand * kruemmung) - 1.0).clamp(-0.5, 2.5);
            let a = m.tempo * m.tempo;
            let v = (-m.dt / 30.0).exp();
            self.aa = (self.aa * v + a * a * m.dt).max(1.0);
            self.ab = self.ab * v + a * mehr * m.dt;
        }
    }
}

pub struct Assistent {
    pub ein: Einstellungen,
    pub masse: Masse,
    zustand: Zustand,
    pfad: Option<Pfad>,
    gelernt: Gelernt,
    /// 0 bis 1, blendet die Lenkung ein und aus
    anteil: f64,
    ausblenden: f64,
    lenkung: f64,
    /// zuletzt gesendete Werte, neuester hinten
    gesendet: VecDeque<f64>,
    /// langsam mitlaufender Nullpunkt des Lenkrads
    ruhelage: f64,
    person: f64,
    /// Steckt der eigene Anteil in der gemeldeten Lenkeingabe? Dazu die Summen, aus denen das folgt.
    sichtbar: bool,
    /// Gemessene Verzögerung in Bildern, dazu die Restbewegung der Person für jede mögliche Verzögerung
    verzug: Option<usize>,
    unruhe: [f64; VERZUG_MAX],
    reste: Option<[f64; VERZUG_MAX]>,
    bewegt: f64,
    seit_uebernahme: f64,
    gg: f64,
    ge: f64,
    lenkt_seit: f64,
    ohne_wirkung: f64,
    integral: f64,
    daneben: f64,
    ruhig_seit: f64,
    gewarnt: Option<Grund>,
    schnell_gewarnt: f64,
    sperre: Option<Grund>,
    such_pause: f64,
    letzter_ort: Option<Punkt>,
    letzte_hinterachse: Option<Punkt>,
    /// Um diesen Winkel weicht die Bewegung der Hinterachse von der Längsrichtung des LKW ab
    schlupf: f64,
}

impl Assistent {
    pub fn neu(ein: Einstellungen) -> Self {
        Assistent {
            ein,
            masse: Masse::default(),
            zustand: Zustand::Aus,
            pfad: None,
            gelernt: Gelernt::neu(),
            anteil: 0.0,
            ausblenden: 0.25,
            lenkung: 0.0,
            gesendet: VecDeque::new(),
            ruhelage: 0.0,
            person: 0.0,
            sichtbar: true,
            verzug: None,
            unruhe: [0.0; VERZUG_MAX],
            reste: None,
            bewegt: 0.0,
            seit_uebernahme: 0.0,
            gg: 2e-4,
            ge: 2e-4,
            lenkt_seit: 0.0,
            ohne_wirkung: 0.0,
            integral: 0.0,
            daneben: 0.0,
            ruhig_seit: 0.0,
            gewarnt: None,
            schnell_gewarnt: 0.0,
            sperre: None,
            such_pause: 0.0,
            letzter_ort: None,
            letzte_hinterachse: None,
            schlupf: 0.0,
        }
    }

    pub fn zustand(&self) -> Zustand {
        self.zustand
    }

    pub fn pfad(&self) -> Option<&Pfad> {
        self.pfad.as_ref()
    }

    /// (Radeinschlag je Lenkeingabe, Untersteuern)
    pub fn gelernt(&self) -> (f64, f64) {
        (self.gelernt.einschlag(), self.gelernt.untersteuern())
    }

    /// Lenkanteil der Person, links positiv
    pub fn person(&self) -> f64 {
        self.person
    }

    pub fn umschalten(&mut self) -> Ereignis {
        if self.zustand == Zustand::Aus {
            self.zustand = Zustand::Bereit;
            self.sperre = None;
            self.ruhig_seit = 10.0;
            Ereignis::Eingeschaltet
        } else {
            self.abgeben(Grund::Taste, 0.25);
            self.zustand = Zustand::Aus;
            Ereignis::Ausgeschaltet(Grund::Taste)
        }
    }

    /// Spiel pausiert, Menü offen oder LKW gewechselt: sofort alles auf null
    pub fn anhalten(&mut self, grund: Grund) -> Option<Ereignis> {
        let lenkte = self.zustand == Zustand::Lenkt;
        if lenkte {
            self.zustand = Zustand::Bereit;
        }
        self.pfad = None;
        self.anteil = 0.0;
        self.lenkung = 0.0;
        self.gesendet.clear();
        self.reste = None;
        self.ruhig_seit = 0.0;
        self.letzter_ort = None;
        self.letzte_hinterachse = None;
        lenkte.then_some(Ereignis::Abgegeben(grund))
    }

    fn abgeben(&mut self, grund: Grund, dauer: f64) -> Ereignis {
        self.zustand = Zustand::Bereit;
        self.ausblenden = dauer;
        self.pfad = None;
        self.integral = 0.0;
        self.daneben = 0.0;
        self.ruhig_seit = 0.0;
        self.gewarnt = None;
        self.such_pause = 0.0;
        self.sperre = Some(grund);
        Ereignis::Abgegeben(grund)
    }

    /// Trennt den Anteil der Person von dem, was der Assistent selbst gesendet hat.
    /// Das Spiel verarbeitet gesendete Werte einige Bilder später; wie viele, wird beim Fahren gemessen.
    fn person_bestimmen(&mut self, m: &Messung, dt: f64) {
        // Kurz nach dem Übernehmen lässt die Person das Lenkrad los, das würde beide Messungen hier verfälschen
        self.seit_uebernahme = if self.zustand == Zustand::Lenkt { self.seit_uebernahme + dt } else { 0.0 };
        let ruhig = self.seit_uebernahme > 2.0;
        // Ob das Spiel den eigenen Anteil in seiner Lenkeingabe überhaupt mitmeldet, steht nirgends fest.
        // Deshalb wird es beim Fahren geprüft.
        if let Some(&g) = self.gesendet.get(self.gesendet.len().saturating_sub(3)).filter(|_| ruhig) {
            let v = (-dt / 60.0).exp();
            self.gg = self.gg * v + g * g * dt;
            self.ge = self.ge * v + g * m.lenkung_eingang * dt;
            let r = self.ge / self.gg;
            self.sichtbar = if self.sichtbar { r > 0.3 } else { r > 0.7 };
        }
        if !self.sichtbar {
            self.person = m.lenkung_eingang;
            return;
        }
        let n = self.gesendet.len();
        let mut reste = [m.lenkung_eingang; VERZUG_MAX];
        for (i, r) in reste.iter_mut().enumerate().take(n) {
            *r -= self.gesendet[n - 1 - i];
        }
        // Die richtige Verzögerung ist die, bei der von der Person die ruhigste Bewegung übrig bleibt.
        let v = (-dt / 8.0).exp();
        if let Some(alt) = self.reste.replace(reste).filter(|_| n == VERZUG_MAX && ruhig) {
            for i in 0..VERZUG_MAX {
                self.unruhe[i] = self.unruhe[i] * v + (reste[i] - alt[i]).powi(2);
            }
            self.bewegt = self.bewegt * v + (self.gesendet[n - 1] - self.gesendet[n - 2]).powi(2);
        }
        let beste = (0..VERZUG_MAX).min_by(|&a, &b| self.unruhe[a].total_cmp(&self.unruhe[b])).unwrap_or(0);
        if self.bewegt > 3e-5 && self.unruhe[beste] < 0.5 * self.unruhe[self.verzug.unwrap_or(beste)].max(1e-12) {
            self.verzug = Some(beste);
        }
        // Die Verzögerung schwankt um ein Bild, und am Anfang ist sie noch nicht gemessen. Dann zählt der Wert,
        // der am wenigsten nach einem Eingriff aussieht. Ein echter Eingriff verschiebt alle Werte zugleich.
        let moeglich = match self.verzug {
            Some(i) => &reste[i.saturating_sub(1)..(i + 2).min(VERZUG_MAX)],
            None => &reste[..],
        };
        let weg = |x: &f64| (x - self.ruhelage).abs();
        self.person = moeglich.iter().copied().min_by(|a, b| weg(a).total_cmp(&weg(b))).unwrap_or(m.lenkung_eingang);
    }

    /// In Kurven schiebt der LKW leicht nach außen. Ohne diese Messung sähe das aus wie schiefes Fahren,
    /// und die Regelung würde dauerhaft zu weit außen bleiben.
    fn schlupf_messen(&mut self, m: &Messung, hinten: &Punkt, dt: f64) {
        if let Some(alt) = self.letzte_hinterachse {
            let (dx, dz) = (hinten.x - alt.x, hinten.z - alt.z);
            if m.tempo > 3.0 && dx.hypot(dz) > 0.02 && dt > 0.0 {
                let roh = norm(winkel(dx, dz) - (m.richtung - m.gierrate * dt * 0.5)).clamp(-0.08, 0.08);
                self.schlupf += (roh - self.schlupf) * (1.0 - (-dt / 0.4).exp());
            } else if m.tempo <= 3.0 {
                self.schlupf = 0.0;
            }
        }
        self.letzte_hinterachse = Some(*hinten);
    }

    /// Ab diesem Ausschlag lenkt die Person bewusst selbst
    fn schwelle(&self, tempo: f64) -> f64 {
        // Ausschlag, der etwa 1 m/s² Querbeschleunigung ergäbe, in vernünftigen Grenzen
        let quer = self.masse.radstand() / (self.gelernt.einschlag() * tempo.max(3.0).powi(2));
        quer.clamp(0.022, 0.10) * self.ein.uebernahme.clamp(0.3, 4.0)
    }

    pub fn schritt(&mut self, m: &Messung, netz: &Netz) -> Ausgabe {
        let dt = m.dt.clamp(0.0, 0.1);
        let mut ereignis = None;
        self.person_bestimmen(m, dt);
        let fehlt = if self.sichtbar { 0.0 } else { self.gesendet.back().copied().unwrap_or(0.0) };
        self.gelernt.lernen(&Messung { dt, ..*m }, self.masse.radstand(), fehlt);

        // Sprung in der Welt: Fähre, Abschleppen, Schnellreise
        let versetzt = self.letzter_ort.is_some_and(|o| o.abstand(&m.ort) > 5.0 + m.tempo.abs() * 0.3);
        self.letzter_ort = Some(m.ort);
        if versetzt {
            ereignis = self.anhalten(Grund::Versetzt);
            self.letzter_ort = Some(m.ort);
        }

        // Bezugspunkt ist die Hinterachse: Sie folgt der Lenkung ohne Verzögerung durch den eigenen Radstand
        let (sin, cos) = m.richtung.sin_cos();
        let hinten = Punkt {
            x: m.ort.x - sin * self.masse.hinterachse,
            y: m.ort.y,
            z: m.ort.z - cos * self.masse.hinterachse,
        };

        self.schlupf_messen(m, &hinten, dt);
        let eingriff = self.eingriff(m, dt);
        let mut lage = None;
        let mut ziel = self.lenkung;

        if self.zustand == Zustand::Lenkt {
            let grund = eingriff.or_else(|| self.grenzen(m));
            if let Some(g) = grund {
                // Lenkt die Person in dieselbe Richtung weiter, darf der Übergang etwas weicher sein
                let mit = (self.person - self.ruhelage) * self.lenkung > 0.0;
                let dauer = match g {
                    Grund::Lenken if !mit => 0.25,
                    _ => 0.5,
                };
                ereignis = Some(self.abgeben(g, dauer));
            }
        } else if self.zustand == Zustand::Bereit && eingriff.is_none() && self.grenzen(m).is_none() {
            self.ruhig_seit += dt;
        } else {
            self.ruhig_seit = 0.0;
        }

        if self.zustand == Zustand::Bereit && ereignis.is_none() {
            self.suchen(m, netz, &hinten, dt, &mut ereignis);
        }

        if self.zustand == Zustand::Lenkt {
            let weite = self.vorschau(m.tempo);
            let pfad = self.pfad.as_mut().expect("Pfad fehlt beim Lenken");
            pfad.verlaengern(netz, &hinten, weite);
            let l = pfad.lage(&hinten);
            lage = Some(l);
            let (u, e) = self.lenken(m, &l, dt);
            ziel = u;
            ereignis = ereignis.or(e);
            if let Some(g) = self.spurpruefung(m, &l, dt, &mut ereignis) {
                ereignis = Some(self.abgeben(g, 0.5));
            }
        }

        // Ein- und Ausblenden
        if self.zustand == Zustand::Lenkt {
            self.anteil = (self.anteil + dt / 0.5).min(1.0);
            self.lenkung = ziel;
        } else {
            self.anteil = (self.anteil - dt / self.ausblenden.max(0.05)).max(0.0);
            if self.anteil == 0.0 {
                self.lenkung = 0.0;
            }
        }
        let weich = self.anteil * self.anteil * (3.0 - 2.0 * self.anteil);
        let aus = if self.lenkung.is_finite() { (self.lenkung * weich).clamp(-1.0, 1.0) } else { 0.0 };
        self.gesendet.push_back(aus);
        while self.gesendet.len() > VERZUG_MAX {
            self.gesendet.pop_front();
        }
        Ausgabe { lenkung: aus, zustand: self.zustand, lage, ereignis }
    }

    fn vorschau(&self, tempo: f64) -> f64 {
        (tempo * 5.0).clamp(60.0, 160.0)
    }

    /// Greift die Person gerade selbst ein?
    fn eingriff(&mut self, m: &Messung, dt: f64) -> Option<Grund> {
        if m.blinker && self.ein.blinker_gibt_ab {
            return Some(Grund::Blinker);
        }
        if m.bremse > 0.05 && self.ein.bremse_gibt_ab {
            return Some(Grund::Bremse);
        }
        let schwelle = self.schwelle(m.tempo);
        // Das Lenkrad kann durch seine Kraftrückmeldung langsam wandern, ohne dass jemand lenkt.
        // Die Ruhelage läuft deshalb träge mit, aber nur ein kurzes Stück weit.
        let k = 1.0 - (-dt / 1.5).exp();
        if self.ruhelage * self.person >= 0.0 && self.person.abs() < self.ruhelage.abs() {
            // Wer das Lenkrad loslässt, lässt es zur Mitte laufen. Das ist kein Eingriff.
            self.ruhelage = self.person;
        } else {
            if self.ruhelage * self.person < 0.0 {
                self.ruhelage = 0.0; // über die Mitte hinaus zählt nur das Stück ab der Mitte
            }
            let grenze = self.ruhelage.abs().max(1.5 * schwelle);
            self.ruhelage = (self.ruhelage + (self.person - self.ruhelage) * k).clamp(-grenze, grenze);
        }
        let weg = (self.person - self.ruhelage).abs();

        // Kommt vom Gesendeten nichts im Spiel an, sieht das aus wie Gegenlenken in genau gleicher Höhe.
        let gesendet = self.gesendet.back().copied().unwrap_or(0.0);
        let taub = |x: f64| x.abs() < 0.1 * gesendet.abs();
        if gesendet.abs() > 0.4 * schwelle && taub(m.lenkung_eingang) && taub(m.lenkung_wirksam) {
            self.ohne_wirkung += dt;
        } else {
            self.ohne_wirkung = (self.ohne_wirkung - dt).max(0.0);
        }
        if self.ohne_wirkung > 0.4 {
            return Some(Grund::LenkungOhneWirkung);
        }

        if weg > schwelle {
            self.lenkt_seit += dt;
        } else {
            self.lenkt_seit = 0.0;
        }
        (self.lenkt_seit > 0.05 || weg > 2.0 * schwelle).then_some(Grund::Lenken)
    }

    fn grenzen(&self, m: &Messung) -> Option<Grund> {
        let ab = self.ein.ab_kmh.max(5.0) / 3.6;
        let lenkt = self.zustand == Zustand::Lenkt;
        if m.tempo < -0.5 {
            Some(Grund::Rueckwaerts)
        } else if m.tempo < if lenkt { ab * 0.6 } else { ab } {
            Some(Grund::ZuLangsam)
        } else {
            None
        }
    }

    fn suchen(&mut self, m: &Messung, netz: &Netz, hinten: &Punkt, dt: f64, ereignis: &mut Option<Ereignis>) {
        match self.sperre {
            Some(Grund::LenkungOhneWirkung) => {
                self.zustand = Zustand::Aus;
                *ereignis = Some(Ereignis::Ausgeschaltet(Grund::LenkungOhneWirkung));
                return;
            }
            Some(_) if !self.ein.automatisch_weiter => {
                self.zustand = Zustand::Aus;
                return;
            }
            _ => {}
        }
        // Nach einem Eingriff erst warten, bis die Person eine Weile nichts mehr tut
        let warten = match self.sperre {
            None => 0.2,
            Some(Grund::Kreuzung | Grund::KarteZuEnde) => 2.0,
            Some(_) => 1.5,
        };
        self.such_pause -= dt;
        if self.ruhig_seit < warten || self.such_pause > 0.0 || self.anteil > 0.0 {
            return;
        }
        self.such_pause = 0.2;
        let Some(mut pfad) = Pfad::beginnen(netz, hinten, m.richtung) else { return };
        pfad.verlaengern(netz, hinten, self.vorschau(m.tempo));
        let l = pfad.lage(hinten);
        let schief = norm(m.richtung + self.schlupf - l.richtung);
        let gerade = schief.abs() < 0.09;
        // Nicht übernehmen, während der LKW gerade aus der Spur hinausfährt: Das Einblenden käme zu spät
        let dreht = m.gierrate - pfad.kruemmung(l.s) * m.tempo;
        let gleich = l.links + (schief + 0.5 * dreht) * m.tempo;
        let (jetzt, gleich) = (l.links + self.ein.versatz, gleich + self.ein.versatz);
        let grenze = if gleich * jetzt > 0.0 && gleich.abs() > jetzt.abs() + 0.1 { 0.6 } else { 0.85 };
        let mittig = jetzt.abs() < 1.0 && gleich.abs() < grenze;
        if gerade && mittig && l.rest > self.rest_mindestens(m.tempo) * 1.6 {
            self.pfad = Some(pfad);
            self.zustand = Zustand::Lenkt;
            self.sperre = None;
            self.gewarnt = None;
            self.integral = 0.0;
            self.daneben = 0.0;
            self.ohne_wirkung = 0.0;
            // Was die Person gerade hält, zum Beispiel in einer Kurve, gilt als Ausgangslage
            self.ruhelage = self.person;
            self.lenkung = 0.0;
            *ereignis = Some(Ereignis::Uebernommen);
        }
    }

    /// So viel bekannter Weg muss mindestens vor dem LKW liegen
    fn rest_mindestens(&self, tempo: f64) -> f64 {
        tempo * 1.0 + 4.0
    }

    fn lenken(&mut self, m: &Messung, l: &Lage, dt: f64) -> (f64, Option<Ereignis>) {
        let pfad = self.pfad.as_ref().expect("Pfad fehlt beim Lenken");
        let v = m.tempo.max(2.0);
        let radstand = self.masse.radstand();
        let (einschlag, unter) = (self.gelernt.einschlag(), self.gelernt.untersteuern());

        // Der Einschlag wirkt erst nach Verzögerung, also die Krümmung etwas weiter vorn nehmen
        let k = pfad.kruemmung(l.s + v * 0.22 + radstand * 0.5);

        // In Kurven läuft der Auflieger innen, der Zug darf dafür halb so viel nach außen
        let aussen = if self.ein.kurvenausgleich {
            let mitte = pfad.kruemmung(l.s);
            let innen = self.masse.auflieger.powi(2) * 0.5 * mitte;
            (0.5 * innen).clamp(-0.35, 0.35)
        } else {
            0.0
        };
        // In einer Linkskurve ist außen rechts, also Zielversatz nach rechts
        let soll = -self.ein.versatz.clamp(-0.8, 0.8) - aussen;
        let quer = (l.links - soll).clamp(-1.5, 1.5);
        let schief = norm(m.richtung + self.schlupf - l.richtung).sin();

        // Rückführung: Abweichung klingt über die Strecke `weg` aus, gut gedämpft
        let weg = (v * 1.05).max(7.5) / self.ein.straffheit.clamp(0.5, 1.6).sqrt();
        let rueck = quer / (weg * weg) + 2.0 * 0.95 * schief / weg;

        // Langsamer Ausgleich für Seitenwind, Straßenneigung und kleine Fehler
        if self.anteil >= 1.0 && quer.abs() < 0.8 {
            self.integral = (self.integral + quer * dt * 0.10).clamp(-0.35, 0.35);
        }
        let k_soll = k - rueck - self.integral / (weg * weg);

        // Mehr Querbeschleunigung als sinnvoll wird nie angefordert
        let k_max = 4.2 / (v * v);
        let k_soll = k_soll.clamp(-k_max, k_max);
        let radwinkel = (radstand * k_soll).atan() * (1.0 + unter * v * v);
        // Der Person kleine Bewegungen lassen, aber einen dauerhaften Versatz des Lenkrads ausgleichen
        let ziel = (radwinkel / einschlag - self.ruhelage).clamp(-0.9, 0.9);

        // Sanft wird es durch die weiche Rückführung und den geglätteten Pfad. Die Grenze hier fängt nur
        // Ausreißer ab; enger gestellt bringt sie den LKW ins Pendeln.
        let tempo_max = (14.0 * radstand / (einschlag * v * v)).clamp(0.12, 2.0) * dt;
        let u = self.lenkung + (ziel - self.lenkung).clamp(-tempo_max, tempo_max);

        // Vor zu schnell gefahrenen Kurven warnen, gebremst wird hier nicht
        self.schnell_gewarnt -= dt;
        let scharf = pfad.staerkste_kruemmung(l.s, l.s + v * 3.0) * v * v;
        let mut ereignis = None;
        if scharf > 3.2 && self.schnell_gewarnt <= 0.0 {
            self.schnell_gewarnt = 8.0;
            ereignis = Some(Ereignis::ZuSchnell);
        }
        (u, ereignis)
    }

    fn spurpruefung(&mut self, m: &Messung, l: &Lage, dt: f64, ereignis: &mut Option<Ereignis>) -> Option<Grund> {
        let pfad = self.pfad.as_ref()?;
        let grund = match pfad.ende {
            PfadEnde::Offen => None,
            PfadEnde::Kreuzung => Some(Grund::Kreuzung),
            PfadEnde::Luecke => Some(Grund::KarteZuEnde),
        };
        if let Some(g) = grund {
            if l.rest < self.rest_mindestens(m.tempo) {
                return Some(g);
            }
            if l.rest < m.tempo * 4.0 + 10.0 && self.gewarnt != Some(g) {
                self.gewarnt = Some(g);
                *ereignis = ereignis.or(Some(Ereignis::Vorwarnung(g)));
            }
        }
        let schief = norm(m.richtung - l.richtung).abs();
        if l.links.abs() > 1.25 || schief > 0.35 {
            self.daneben += dt;
        } else {
            self.daneben = 0.0;
        }
        (self.daneben > 0.5 || l.links.abs() > 2.2).then_some(Grund::SpurVerlassen)
    }
}
