//! Macht aus den Kartendateien des Spiels ein Netz von Fahrspuren.
//!
//! Achsen wie im Spiel: x nach Osten, y nach oben, z nach Süden. Winkel zählen
//! gegen den Uhrzeigersinn von oben gesehen, 0 ist Norden (wie in der Telemetrie).

use crate::archiv::Spiel;
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

pub const SPURBREITE: f64 = 4.5;
/// Kantenlänge eines Suchfelds in Metern
const FELD: f64 = 100.0;
/// Merker-Bit einer Straße: Linksverkehr
const LINKSVERKEHR: u32 = 1 << 15;
const KOPF: usize = 4 + 8 + 40; // Art, Kennung, Hüllkörper
const MAX_FELDER: i32 = 60;

pub fn winkel(dx: f64, dz: f64) -> f64 {
    (-dx).atan2(-dz)
}

/// Auf (-π, π] bringen
pub fn norm(mut w: f64) -> f64 {
    w %= 2.0 * PI;
    if w > PI {
        w -= 2.0 * PI
    } else if w <= -PI {
        w += 2.0 * PI
    }
    w
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Punkt {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Punkt {
    pub fn abstand(&self, b: &Punkt) -> f64 {
        (self.x - b.x).hypot(self.z - b.z)
    }
}

/// Eine Spur im Querschnitt einer Straßenart
#[derive(Clone, Copy, Debug)]
pub struct SpurLage {
    /// Meter rechts der Straßenlinie (in Richtung der Straße gesehen)
    pub rechts: f64,
    pub vorwaerts: bool,
}

#[derive(Clone, Debug, Default)]
pub struct StrassenArt {
    pub name: String,
    pub spuren: Vec<SpurLage>,
}

#[derive(Clone, Copy)]
pub struct Strasse {
    p: [[i32; 3]; 2],
    d: [[f32; 3]; 2],
    laenge: f32,
    pub art: u16,
    /// Art der Straße davor. Weicht deren Breite ab, blendet das Spiel sie über die ganze Länge dieser Straße um.
    vorher: u16,
    links: bool,
}

/// Fahrlinie innerhalb einer Kreuzung
#[derive(Clone, Copy)]
pub struct Fahrlinie {
    p: [[f32; 3]; 2],
    d: [[f32; 3]; 2],
    laenge: f32,
}

#[derive(Clone, Copy)]
pub struct Kreuzung {
    modell: u16,
    p: [i32; 3],
    ursprung: [f32; 3],
    cos: f32,
    sin: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct SpurNr {
    pub stueck: u32,
    pub unter: u16,
}

/// Eine Spur als Kurve im Raum, in Fahrtrichtung durchlaufen
#[derive(Clone, Copy)]
pub struct Bogen {
    p0: [f64; 3],
    d0: [f64; 3],
    p1: [f64; 3],
    d1: [f64; 3],
    pub laenge: f64,
    rechts: f64,
    /// Mehr an Versatz am Anfang, läuft bis zum Ende weich auf null
    rechts_anfang: f64,
    rueckwaerts: bool,
}

impl Bogen {
    /// Punkt und Fahrtrichtung bei `t` von 0 (Anfang) bis 1 (Ende)
    pub fn bei(&self, t: f64) -> (Punkt, f64) {
        let t = if self.rueckwaerts { 1.0 - t } else { t };
        let (t2, t3) = (t * t, t * t * t);
        let (a, b, c, d) = (2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, 3.0 * t2 - 2.0 * t3, t3 - t2);
        let (a1, b1, c1, d1) = (6.0 * t2 - 6.0 * t, 3.0 * t2 - 4.0 * t + 1.0, 6.0 * t - 6.0 * t2, 3.0 * t2 - 2.0 * t);
        let m = self.laenge;
        let ort = |i: usize| a * self.p0[i] + b * m * self.d0[i] + c * self.p1[i] + d * m * self.d1[i];
        let weg = |i: usize| a1 * self.p0[i] + b1 * m * self.d0[i] + c1 * self.p1[i] + d1 * m * self.d1[i];
        let (dx, dz) = (weg(0), weg(2));
        let n = dx.hypot(dz).max(1e-9);
        // rechts von (dx, dz) liegt (-dz, dx)
        let (rx, rz) = (-dz / n, dx / n);
        let rechts = self.rechts + self.rechts_anfang * a;
        let quer = self.rechts_anfang * a1;
        let p = Punkt { x: ort(0) + rx * rechts, y: ort(1), z: ort(2) + rz * rechts };
        let w = winkel(dx + rx * quer, dz + rz * quer);
        (p, if self.rueckwaerts { norm(w + PI) } else { w })
    }

    /// Nächster Punkt: (t, Abstand in der Ebene)
    pub fn naechster(&self, p: &Punkt) -> (f64, f64) {
        let n = (self.laenge / 8.0).ceil().clamp(4.0, 40.0) as usize;
        let ab = |t: f64| self.bei(t).0.abstand(p);
        let (mut best, mut d) = (0.0, f64::MAX);
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let e = ab(t);
            if e < d {
                (best, d) = (t, e);
            }
        }
        let mut schritt = 0.5 / n as f64;
        while schritt * self.laenge > 0.01 {
            for t in [best - schritt, best + schritt] {
                let t = t.clamp(0.0, 1.0);
                let e = ab(t);
                if e < d {
                    (best, d) = (t, e);
                }
            }
            schritt *= 0.5;
        }
        (best, d)
    }
}

#[derive(Default)]
pub struct Netz {
    pub arten: Vec<StrassenArt>,
    pub strassen: Vec<Strasse>,
    modelle: Vec<Vec<Fahrlinie>>,
    modellnamen: Vec<String>,
    pub kreuzungen: Vec<Kreuzung>,
    felder: HashMap<(i32, i32), Vec<u32>>,
    pub bericht: String,
}

/// Treffer der Spursuche
#[derive(Clone, Copy, Debug)]
pub struct Treffer {
    pub nr: SpurNr,
    pub t: f64,
    pub abstand: f64,
    pub winkelfehler: f64,
}

impl Netz {
    pub fn ist_strasse(&self, nr: SpurNr) -> Option<&Strasse> {
        self.strassen.get(nr.stueck as usize)
    }

    pub fn artname(&self, nr: SpurNr) -> &str {
        self.ist_strasse(nr).map_or("Kreuzung", |s| &self.arten[s.art as usize].name)
    }

    /// Name der Straßenart oder des Kreuzungsmodells, für Protokoll und Fehlersuche
    pub fn modellname(&self, nr: SpurNr) -> &str {
        match self.kreuzungen.get((nr.stueck as usize).wrapping_sub(self.strassen.len())) {
            Some(k) => &self.modellnamen[k.modell as usize],
            None => self.artname(nr),
        }
    }

    fn spurzahl(&self, stueck: u32) -> usize {
        match self.strassen.get(stueck as usize) {
            Some(s) => self.arten[s.art as usize].spuren.len(),
            None => self.modelle[self.kreuzungen[stueck as usize - self.strassen.len()].modell as usize].len(),
        }
    }

    /// Spuren in Fahrtrichtung der angegebenen Spur
    pub fn spuren_gleiche_richtung(&self, nr: SpurNr) -> usize {
        self.ist_strasse(nr).map_or(0, |s| {
            let a = &self.arten[s.art as usize].spuren;
            a.iter().filter(|x| x.vorwaerts == a[nr.unter as usize].vorwaerts).count()
        })
    }

    pub fn bogen(&self, nr: SpurNr) -> Bogen {
        let welt = |p: [i32; 3]| [p[0] as f64 / 256.0, p[1] as f64 / 256.0, p[2] as f64 / 256.0];
        if let Some(s) = self.strassen.get(nr.stueck as usize) {
            let (hier, davor) = (&self.arten[s.art as usize].spuren, &self.arten[s.vorher as usize].spuren);
            let l = hier[nr.unter as usize];
            let gleich = hier.len() == davor.len() && hier.iter().zip(davor).all(|(a, b)| a.vorwaerts == b.vorwaerts);
            return Bogen {
                rechts_anfang: if gleich { davor[nr.unter as usize].rechts - l.rechts } else { 0.0 },
                p0: welt(s.p[0]),
                d0: s.d[0].map(f64::from),
                p1: welt(s.p[1]),
                d1: s.d[1].map(f64::from),
                laenge: s.laenge as f64,
                rechts: l.rechts,
                rueckwaerts: l.vorwaerts == s.links,
            };
        }
        let k = &self.kreuzungen[nr.stueck as usize - self.strassen.len()];
        let f = &self.modelle[k.modell as usize][nr.unter as usize];
        let (c, s, o) = (k.cos as f64, k.sin as f64, welt(k.p));
        let dreh = |v: [f64; 3]| [v[0] * c - v[2] * s, v[1], v[0] * s + v[2] * c];
        let ort = |p: [f32; 3]| {
            let v = dreh([0, 1, 2].map(|i| (p[i] - k.ursprung[i]) as f64));
            [o[0] + v[0], o[1] + v[1], o[2] + v[2]]
        };
        Bogen {
            p0: ort(f.p[0]),
            d0: dreh(f.d[0].map(f64::from)),
            p1: ort(f.p[1]),
            d1: dreh(f.d[1].map(f64::from)),
            laenge: f.laenge as f64,
            rechts: 0.0,
            rechts_anfang: 0.0,
            rueckwaerts: false,
        }
    }

    fn feld(p: &Punkt) -> (i32, i32) {
        ((p.x / FELD).floor() as i32, (p.z / FELD).floor() as i32)
    }

    /// Dreht einen Ort der Karte in die Maße des Kreuzungsmodells. So muss nicht jede der oft Hunderten
    /// Linien einzeln in die Welt gedreht werden.
    fn im_modell(k: &Kreuzung, p: &Punkt) -> (f32, f32) {
        let (c, s) = (k.cos as f64, k.sin as f64);
        let (x, z) = (p.x - k.p[0] as f64 / 256.0, p.z - k.p[2] as f64 / 256.0);
        ((x * c + z * s) as f32 + k.ursprung[0], (z * c - x * s) as f32 + k.ursprung[2])
    }

    /// Alle Spuren, auf denen ein Fahrzeug an diesem Ort mit dieser Richtung fahren könnte
    pub fn suche(&self, p: &Punkt, richtung: f64, weit: f64, schraeg: f64) -> Vec<Treffer> {
        let mut aus: Vec<Treffer> = Vec::new();
        let mut pruefen = |nr: SpurNr| {
            let b = self.bogen(nr);
            let (t, abstand) = b.naechster(p);
            let (q, w) = b.bei(t);
            let winkelfehler = norm(richtung - w);
            if abstand <= weit && winkelfehler.abs() <= schraeg && (q.y - p.y).abs() < 4.0 {
                aus.push(Treffer { nr, t, abstand, winkelfehler });
            }
        };
        // Wer höchstens `weit` neben einer Linie ist, dessen Wege zu beiden Enden sind zusammen kaum länger als sie
        for &stueck in self.felder.get(&Self::feld(p)).into_iter().flatten() {
            if let Some(k) = self.kreuzungen.get((stueck as usize).wrapping_sub(self.strassen.len())) {
                let (x, z) = Self::im_modell(k, p);
                for (unter, l) in self.modelle[k.modell as usize].iter().enumerate() {
                    let weg: f32 = l.p.iter().map(|e| (e[0] - x).hypot(e[2] - z)).sum();
                    if weg <= l.laenge * 1.05 + 2.0 * weit as f32 + 0.5 {
                        pruefen(SpurNr { stueck, unter: unter as u16 });
                    }
                }
            } else {
                let s = &self.strassen[stueck as usize];
                let weg: f64 =
                    s.p.iter().map(|e| (e[0] as f64 / 256.0 - p.x).hypot(e[2] as f64 / 256.0 - p.z)).sum();
                if weg <= s.laenge as f64 * 1.05 + 80.0 {
                    (0..self.spurzahl(stueck) as u16).for_each(|unter| pruefen(SpurNr { stueck, unter }));
                }
            }
        }
        aus.sort_by(|a, b| a.abstand.total_cmp(&b.abstand));
        aus
    }
    /// Spuren, die dort anfangen, wo eine andere aufhört
    pub fn anschluss(&self, ende: &Punkt, richtung: f64, weit: f64) -> Vec<(SpurNr, f64)> {
        let mut aus: Vec<(SpurNr, f64)> = Vec::new();
        let mut pruefen = |nr: SpurNr| {
            let (p, w) = self.bogen(nr).bei(0.0);
            let d = p.abstand(ende);
            if d <= weit && norm(w - richtung).abs() < 0.17 && (p.y - ende.y).abs() < 2.5 {
                aus.push((nr, d));
            }
        };
        for &stueck in self.felder.get(&Self::feld(ende)).into_iter().flatten() {
            let Some(k) = self.kreuzungen.get((stueck as usize).wrapping_sub(self.strassen.len())) else {
                // Straßen können nur an ihren beiden Enden anschließen; keine ist breiter als 40 m
                let s = &self.strassen[stueck as usize];
                let nah = |p: &[i32; 3]| {
                    (p[0] as f64 / 256.0 - ende.x).abs() < 40.0 && (p[2] as f64 / 256.0 - ende.z).abs() < 40.0
                };
                if s.p.iter().any(nah) {
                    (0..self.spurzahl(stueck) as u16).for_each(|unter| pruefen(SpurNr { stueck, unter }));
                }
                continue;
            };
            let (x, z) = Self::im_modell(k, ende);
            let weit = weit as f32 + 0.05;
            for (unter, l) in self.modelle[k.modell as usize].iter().enumerate() {
                if (l.p[0][0] - x).abs() <= weit && (l.p[0][2] - z).abs() <= weit {
                    pruefen(SpurNr { stueck, unter: unter as u16 });
                }
            }
        }
        aus.sort_by(|a, b| a.1.total_cmp(&b.1));
        aus
    }
    fn felder_fuellen(&mut self) {
        let mut felder: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for stueck in 0..(self.strassen.len() + self.kreuzungen.len()) as u32 {
            let (mut a, mut b) = ([f64::MAX; 2], [f64::MIN; 2]);
            for unter in 0..self.spurzahl(stueck) as u16 {
                let bogen = self.bogen(SpurNr { stueck, unter });
                for i in 0..=8 {
                    let p = bogen.bei(i as f64 / 8.0).0;
                    a = [a[0].min(p.x), a[1].min(p.z)];
                    b = [b[0].max(p.x), b[1].max(p.z)];
                }
            }
            if a[0] > b[0] {
                continue;
            }
            let unten = Self::feld(&Punkt { x: a[0] - 8.0, y: 0.0, z: a[1] - 8.0 });
            let oben = Self::feld(&Punkt { x: b[0] + 8.0, y: 0.0, z: b[1] + 8.0 });
            if oben.0 - unten.0 > MAX_FELDER || oben.1 - unten.1 > MAX_FELDER {
                continue; // kaputter Eintrag
            }
            for i in unten.0..=oben.0 {
                for j in unten.1..=oben.1 {
                    felder.entry((i, j)).or_default().push(stueck);
                }
            }
        }
        felder.values_mut().for_each(|v| v.shrink_to_fit());
        self.felder = felder;
    }
}

// ---------- Definitionsdateien ----------

/// Zerlegt eine SII-Datei in (Art, Name, Inhalt)
fn bloecke(text: &str) -> Vec<(String, String, String)> {
    let sauber: String = text
        .lines()
        .map(|z| z.split('#').next().unwrap_or("").split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    let mut aus = Vec::new();
    let mut rest = sauber.as_str();
    while let Some(auf) = rest.find('{') {
        let kopf = &rest[..auf];
        let innen = &rest[auf + 1..];
        if let Some((art, name)) = kopf.trim_end().rsplit('\n').next().unwrap_or("").split_once(':') {
            if let Some(zu) = innen.find('}') {
                aus.push((art.trim().to_string(), name.trim().to_string(), innen[..zu].to_string()));
                rest = &innen[zu + 1..];
                continue;
            }
        }
        rest = innen;
    }
    aus
}

fn felder<'a>(inhalt: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    inhalt.lines().filter_map(move |z| {
        let (k, v) = z.split_once(':')?;
        let k = k.trim().split('[').next()?;
        (k == name).then(|| v.trim())
    })
}

fn zahl(s: &str) -> Option<f64> {
    s.trim().parse().ok()
}

fn mit_einschluss(spiel: &Spiel, text: String) -> String {
    let mut aus = text.clone();
    for z in text.lines().filter(|z| z.trim_start().starts_with("@include")) {
        if let Some(t) = z.split('"').nth(1).and_then(|n| {
            let n = if n.starts_with('/') { n.to_string() } else { format!("def/world/{n}") };
            spiel.text(&n)
        }) {
            aus.push('\n');
            aus.push_str(&t);
        }
    }
    aus
}

/// Nur Spuren, auf denen ein LKW fahren kann. Schienen und Sperrflächen behalten ihren Platz, zählen aber nicht.
fn befahrbar(art: &str) -> bool {
    !art.starts_with("traffic_lane.rail") && !art.starts_with("traffic_lane.no_vehicles")
}

fn strassenart(inhalt: &str) -> StrassenArt {
    let liste = |n: &str| felder(inhalt, n).map(str::to_string).collect::<Vec<_>>();
    let versatz = |n: &str| {
        felder(inhalt, n)
            .map(|v| v.trim_start_matches('(').split(',').next().and_then(zahl).unwrap_or(0.0))
            .collect::<Vec<_>>()
    };
    let (rechts, links) = (liste("lanes_right"), liste("lanes_left"));
    let (vr, vl) = (versatz("lane_offsets_right"), versatz("lane_offsets_left"));
    let mitte = felder(inhalt, "road_offset").next().and_then(zahl).unwrap_or(0.0);
    let mut spuren = Vec::new();
    // Bei Einbahnstraßen liegt die Straßenlinie in der Mitte; bei ungerader Zahl eine Spur mehr links davon.
    let beide = !rechts.is_empty() && !links.is_empty();
    for (namen, dx, seite) in [(&rechts, &vr, 1.0), (&links, &vl, -1.0)] {
        let anfang = if beide { 0.0 } else { -SPURBREITE * namen.len().div_ceil(2) as f64 };
        for (i, art) in namen.iter().enumerate() {
            let x = anfang + SPURBREITE * (i as f64 + 0.5) + dx.get(i).copied().unwrap_or(0.0) + mitte;
            if befahrbar(art) {
                spuren.push(SpurLage { rechts: seite * x, vorwaerts: seite > 0.0 });
            }
        }
    }
    let name = felder(inhalt, "name").next().unwrap_or("").trim_matches('"').to_string();
    StrassenArt { name, spuren }
}

// ---------- Binärdateien ----------

struct Leser<'a>(&'a [u8]);

impl Leser<'_> {
    fn u32(&self, i: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.0.get(i..i + 4)?.try_into().ok()?))
    }
    fn u64(&self, i: usize) -> Option<u64> {
        Some(u64::from_le_bytes(self.0.get(i..i + 8)?.try_into().ok()?))
    }
    fn f32(&self, i: usize) -> Option<f32> {
        self.u32(i).map(f32::from_bits)
    }
    fn drei(&self, i: usize) -> Option<[f32; 3]> {
        Some([self.f32(i)?, self.f32(i + 4)?, self.f32(i + 8)?])
    }
    /// Vorwärtsrichtung (-Z) einer Drehung, gespeichert als w, x, y, z
    fn richtung(&self, i: usize) -> Option<[f32; 3]> {
        let (w, x, y, z) = (self.f32(i)?, self.f32(i + 4)?, self.f32(i + 8)?, self.f32(i + 12)?);
        Some([-2.0 * (x * z + w * y), -2.0 * (y * z - w * x), -(1.0 - 2.0 * (x * x + y * y))])
    }
}

fn token(mut v: u64) -> String {
    const ZEICHEN: &[u8; 38] = b"\x000123456789abcdefghijklmnopqrstuvwxyz_";
    let mut s = String::new();
    while v > 0 {
        s.push(ZEICHEN[(v % 38) as usize] as char);
        v /= 38;
    }
    s
}

struct Modell {
    knoten: Vec<([f32; 3], [f32; 3])>,
    linien: Vec<Fahrlinie>,
}

fn modell(b: &[u8]) -> Option<Modell> {
    let l = Leser(b);
    if l.u32(0)? != 25 {
        return None; // unbekannte Fassung: lieber keine Spur als eine falsche
    }
    let (nk, nl) = (l.u32(4)? as usize, l.u32(8)? as usize);
    let (ok, ol) = (l.u32(48)? as usize, l.u32(52)? as usize);
    if nk > 200 || nl > 5000 {
        return None;
    }
    let knoten = (0..nk).map(|i| Some((l.drei(ok + 104 * i + 16)?, l.drei(ok + 104 * i + 28)?))).collect::<Option<_>>()?;
    let linien = (0..nl)
        .map(|i| {
            let o = ol + 132 * i;
            Some(Fahrlinie {
                p: [l.drei(o + 16)?, l.drei(o + 28)?],
                d: [l.richtung(o + 40)?, l.richtung(o + 56)?],
                laenge: l.f32(o + 72)?,
            })
        })
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .filter(|f| f.laenge.is_finite() && f.laenge > 0.05 && f.laenge < 2000.0)
        .collect();
    Some(Modell { knoten, linien })
}

struct Knoten {
    p: [i32; 3],
    d: [f32; 3],
}

#[derive(Default)]
struct Sektor {
    strassen: Vec<(u64, u32, u64, u64, f32)>, // Art, Merker, Anfang, Ende, Länge
    kreuzungen: Vec<(u64, Vec<u64>, usize)>,  // Modell, Knoten, Ursprung
    knoten: Vec<(u64, Knoten)>,
}

fn sektor(b: &[u8]) -> Option<Sektor> {
    let l = Leser(b);
    let n = b.len();
    if n < 40 {
        return None;
    }
    // Die Knotentabelle steht am Ende: Anzahl, je 56 Byte, dann eine Liste mit 8-Byte-Kennungen bis zum Dateiende.
    let mut tabelle: Option<(usize, usize)> = None;
    for at in 16..n - 8 {
        let k = l.u32(at)? as usize;
        let ende = at + 4 + 56 * k;
        if k == 0 || ende + 4 > n || ende + 4 + 8 * l.u32(ende)? as usize != n {
            continue;
        }
        let sauber = (0..k).all(|i| {
            let o = at + 4 + 56 * i + 20;
            ((0..4).map(|j| l.f32(o + 4 * j).unwrap_or(9.0).powi(2)).sum::<f32>() - 1.0).abs() < 0.01
        });
        if sauber && tabelle.is_none_or(|t| k > t.1) {
            tabelle = Some((at, k));
        }
    }
    let (grenze, anzahl) = tabelle?;
    let mut s = Sektor::default();
    let mut vor: HashMap<u64, u64> = HashMap::new();
    let mut zurueck: HashMap<u64, u64> = HashMap::new();
    for i in 0..anzahl {
        let o = grenze + 4 + 56 * i;
        let uid = l.u64(o)?;
        let p = [l.u32(o + 8)? as i32, l.u32(o + 12)? as i32, l.u32(o + 16)? as i32];
        s.knoten.push((uid, Knoten { p, d: l.richtung(o + 20)? }));
        for (feld, karte) in [(36, &mut zurueck), (44, &mut vor)] {
            let ziel = l.u64(o + feld)?;
            if ziel != 0 {
                karte.insert(ziel, uid);
            }
        }
    }
    let bekannt: HashSet<u64> = vor.keys().chain(zurueck.keys()).copied().collect();
    let mut p = 16;
    while p + KOPF < grenze {
        let art = b[p];
        if (art != 3 && art != 4) || l.u32(p)? != art as u32 {
            p += 1;
            continue;
        }
        let uid = l.u64(p + 4)?;
        let o = p + KOPF;
        p += 1;
        if !bekannt.contains(&uid) {
            continue;
        }
        if art == 3 {
            let (Some(a), Some(e), Some(laenge)) = (l.u64(o + 197), l.u64(o + 205), l.f32(o + 213)) else { continue };
            let passt = vor.get(&uid).is_none_or(|&k| k == a) && zurueck.get(&uid).is_none_or(|&k| k == e);
            if passt && laenge > 0.1 && laenge < 5000.0 {
                s.strassen.push((l.u64(o + 9)?, l.u32(o)?, a, e, laenge));
            }
        } else {
            let mut kreuzung = || {
                let m = l.u64(o + 5)?;
                let teile = l.u32(o + 21)? as usize;
                let mut q = o + 25 + 8 * (teile < 500).then_some(teile)?;
                let nk = l.u32(q)? as usize;
                (1..60).contains(&nk).then_some(())?;
                let knoten = (0..nk).map(|i| l.u64(q + 4 + 8 * i)).collect::<Option<Vec<_>>>()?;
                q += 4 + 8 * nk;
                let na = l.u32(q)? as usize;
                q += 4 + 8 * (na < 1000).then_some(na)?;
                let ursprung = (l.u32(q + 8)? & 0xffff) as usize;
                (ursprung < nk).then_some(())?;
                s.kreuzungen.push((m, knoten, ursprung));
                Some(())
            };
            kreuzung();
        }
    }
    Some(s)
}

/// Liest die ganze Europakarte. Dauert je nach Rechner einige Sekunden, deshalb im Hintergrund aufrufen.
pub fn laden(spiel: &Spiel, faeden: usize) -> Result<Netz, String> {
    let mut netz = Netz::default();
    // Straßenarten
    let mut arten: HashMap<String, u16> = HashMap::new();
    let mut kreuz_pfad: HashMap<String, String> = HashMap::new();
    let mut gelesen = HashSet::new();
    for (i, name) in spiel.ordner("def/world") {
        let strasse = name.starts_with("road_look.");
        if !strasse && !(name.starts_with("prefab.") && name.ends_with(".sii")) || !gelesen.insert((i, name.clone())) {
            continue;
        }
        let Some((false, b)) = spiel.archive[i].holen(crate::archiv::city(format!("def/world/{name}").as_bytes())) else {
            continue;
        };
        let text = mit_einschluss(spiel, String::from_utf8_lossy(&b).into_owned());
        for (art, name, inhalt) in bloecke(&text) {
            if art == "road_look" {
                let Some(kurz) = name.strip_prefix("road.") else { continue };
                let neu = strassenart(&inhalt);
                match arten.get(kurz) {
                    Some(&i) => netz.arten[i as usize] = neu,
                    None => {
                        arten.insert(kurz.to_string(), netz.arten.len() as u16);
                        netz.arten.push(neu);
                    }
                }
            } else if art == "prefab_model" {
                let pfad = felder(&inhalt, "prefab_desc").next().unwrap_or("").trim_matches('"').to_string();
                if let Some(kurz) = name.strip_prefix("prefab.") {
                    kreuz_pfad.insert(kurz.to_string(), pfad);
                }
            }
        }
    }
    if netz.arten.is_empty() {
        return Err("keine Straßenarten gefunden".into());
    }

    // Sektoren, auf mehrere Fäden verteilt
    let mut namen: HashMap<String, usize> = HashMap::new();
    for (i, n) in spiel.ordner("map/europe") {
        if n.ends_with(".base") {
            namen.insert(n, i);
        }
    }
    if namen.is_empty() {
        return Err("keine Kartensektoren gefunden".into());
    }
    let mut liste: Vec<(String, usize)> = namen.into_iter().collect();
    liste.sort(); // feste Reihenfolge, damit Testläufe wiederholbar sind
    let faeden = faeden.max(1);
    let teile: Vec<(Vec<Sektor>, usize)> = std::thread::scope(|s| {
        let griffe: Vec<_> = (0..faeden)
            .map(|f| {
                let liste = &liste;
                s.spawn(move || {
                    let mut aus = Vec::new();
                    let mut schlecht = 0;
                    for (name, i) in liste.iter().skip(f).step_by(faeden) {
                        let h = crate::archiv::city(format!("map/europe/{name}").as_bytes());
                        match spiel.archive[*i].holen(h) {
                            Some((_, b)) if b.len() < 100 => {}
                            Some((_, b)) => match sektor(&b) {
                                Some(x) => aus.push(x),
                                None => schlecht += 1,
                            },
                            None => schlecht += 1,
                        }
                    }
                    (aus, schlecht)
                })
            })
            .collect();
        griffe.into_iter().map(|g| g.join().unwrap_or_default()).collect()
    });
    let schlecht: usize = teile.iter().map(|t| t.1).sum();
    let mut knoten: HashMap<u64, Knoten> = HashMap::new();
    let mut strassen = Vec::new();
    let mut kreuzungen = Vec::new();
    for s in teile.into_iter().flat_map(|t| t.0) {
        knoten.extend(s.knoten);
        strassen.extend(s.strassen);
        kreuzungen.extend(s.kreuzungen);
    }

    let mut ohne = 0;
    let endet: HashMap<u64, u16> =
        strassen.iter().filter_map(|s| Some((s.3, *arten.get(&token(s.0))?))).collect();
    for (art, merker, anfang, e, laenge) in strassen {
        let a = anfang;
        let (Some(&art), Some(a), Some(e)) = (arten.get(&token(art)), knoten.get(&a), knoten.get(&e)) else {
            ohne += 1;
            continue;
        };
        if !netz.arten[art as usize].spuren.is_empty() {
            let vorher = endet.get(&anfang).copied().unwrap_or(art);
            let links = merker & LINKSVERKEHR != 0;
            netz.strassen.push(Strasse { p: [a.p, e.p], d: [a.d, e.d], laenge, art, vorher, links });
        }
    }

    let mut modelle: HashMap<u64, Option<(u16, Vec<([f32; 3], [f32; 3])>)>> = HashMap::new();
    for (m, ks, ursprung) in kreuzungen {
        let eintrag = modelle.entry(m).or_insert_with(|| {
            let pfad = kreuz_pfad.get(&token(m))?;
            let m = modell(&spiel.datei(pfad)?)?;
            netz.modellnamen.push(pfad.rsplit('/').next().unwrap_or("").to_string());
            netz.modelle.push(m.linien);
            Some(((netz.modelle.len() - 1) as u16, m.knoten))
        });
        let (Some((nr, mk)), Some(k)) = (eintrag, knoten.get(&ks[0])) else {
            ohne += 1;
            continue;
        };
        let Some(&(up, ud)) = mk.get(ursprung) else {
            ohne += 1;
            continue;
        };
        if netz.modelle[*nr as usize].is_empty() {
            continue;
        }
        // Drehung um die Hochachse, die den Modellknoten auf den Kartenknoten legt
        let dreh = (k.d[0] as f64).atan2(-k.d[2] as f64) - (ud[0] as f64).atan2(-ud[2] as f64);
        netz.kreuzungen.push(Kreuzung {
            modell: *nr,
            p: k.p,
            ursprung: up,
            cos: dreh.cos() as f32,
            sin: dreh.sin() as f32,
        });
    }
    if netz.strassen.len() < 1000 {
        return Err(format!("nur {} Straßen gelesen, Kartenformat vermutlich geändert", netz.strassen.len()));
    }
    netz.felder_fuellen();
    netz.bericht = format!(
        "{} Straßenstücke, {} Kreuzungen, {} Straßenarten, {} Sektoren, {} unlesbar, {} ohne Zuordnung",
        netz.strassen.len(),
        netz.kreuzungen.len(),
        netz.arten.len(),
        liste.len(),
        schlecht,
        ohne
    );
    Ok(netz)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn art(text: &str) -> Vec<(f64, bool)> {
        strassenart(text).spuren.iter().map(|s| (s.rechts, s.vorwaerts)).collect()
    }

    #[test]
    fn spuren_im_querschnitt() {
        assert_eq!(
            art("lanes_right[]: traffic_lane.road.local\nlanes_left[]: traffic_lane.road.local"),
            [(2.25, true), (-2.25, false)]
        );
        assert_eq!(art("lanes_right[]: traffic_lane.road.motorway"), [(-2.25, true)]);
        let drei = "lanes_right[]: traffic_lane.road.motorway\n".repeat(3);
        assert_eq!(art(&drei), [(-6.75, true), (-2.25, true), (2.25, true)]);
        // Schiene belegt einen Platz, ist aber keine Fahrspur
        assert_eq!(
            art("road_offset: 2.0\nlanes_right[]: traffic_lane.rail.tram\nlanes_right[]: traffic_lane.road.local\nlanes_left[]: traffic_lane.road.local"),
            [(8.75, true), (-4.25, false)]
        );
    }

    #[test]
    fn bogen_gerade_mit_versatz() {
        let b = Bogen {
            p0: [0.0; 3],
            d0: [0.0, 0.0, -1.0],
            p1: [0.0, 0.0, -100.0],
            d1: [0.0, 0.0, -1.0],
            laenge: 100.0,
            rechts: 2.25,
            rechts_anfang: 0.0,
            rueckwaerts: false,
        };
        let (p, w) = b.bei(0.5);
        assert!((p.x - 2.25).abs() < 1e-9 && (p.z + 50.0).abs() < 1e-9 && w.abs() < 1e-9);
        let (t, d) = b.naechster(&Punkt { x: 3.0, y: 0.0, z: -25.0 });
        assert!((t - 0.25).abs() < 1e-3 && (d - 0.75).abs() < 1e-3);
        // Breiterer Mittelstreifen davor: am Anfang 3 m weiter rechts, am Ende normal
        let u = Bogen { rechts_anfang: 3.0, ..b };
        assert!((u.bei(0.0).0.x - 5.25).abs() < 1e-9 && (u.bei(0.5).0.x - 3.75).abs() < 1e-9 && (u.bei(1.0).0.x - 2.25).abs() < 1e-9);
        assert!(u.bei(0.5).1 > 0.04 && u.bei(0.0).1.abs() < 1e-9);
        let r = Bogen { rueckwaerts: true, rechts: -2.25, ..b };
        let (p, w) = r.bei(0.0);
        assert!((p.x + 2.25).abs() < 1e-9 && (p.z + 100.0).abs() < 1e-9 && (w.abs() - PI).abs() < 1e-9);
    }
}
