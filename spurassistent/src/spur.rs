//! Verfolgt die eigene Fahrspur: sucht sie, setzt sie nach vorn fort und glättet sie.

use crate::karte::{norm, winkel, Netz, Punkt, SpurNr};
use std::collections::{HashMap, VecDeque};

/// Abstand der Stützpunkte in Metern
pub const SCHRITT: f64 = 2.0;
/// So viel Weg bleibt hinter dem LKW stehen
const HINTEN: f64 = 40.0;
/// So weit darf ein Anschluss seitlich springen (schmale auf breite Spur)
const SPRUNG: f64 = 1.3;
/// Auf dieser Strecke gleicht der Pfad einen solchen Sprung aus
const AUSLAUF: f64 = 40.0;
/// Halbe Breite der Glättung in Stützpunkten
const GLATT: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PfadEnde {
    /// Pfad geht weiter, es wurde nur noch nicht weiter gebaut
    Offen,
    /// Hier geht die Spur in mehrere Richtungen, und keine ist eindeutig geradeaus
    Kreuzung,
    /// Die Karte kennt hier keine Fortsetzung
    Luecke,
}

#[derive(Clone)]
pub struct Pfad {
    roh: Vec<Punkt>,
    glatt: Vec<Punkt>,
    /// Richtung und Krümmung je Stützpunkt; Krümmung positiv heißt Linkskurve
    richtung: Vec<f64>,
    kruemmung: Vec<f64>,
    /// Stück, zu dem jeder Rohpunkt gehört
    nummern: Vec<SpurNr>,
    letzte: SpurNr,
    letzte_t: f64,
    /// Schon entschiedene nächste Stücke
    plan: VecDeque<SpurNr>,
    /// Seitlicher Rest vom letzten Anschluss, der auf den nächsten Metern ausläuft
    rest_sprung: (f64, f64),
    seit_sprung: f64,
    pub ende: PfadEnde,
    index: usize,
}

/// Lage des LKW zum Pfad
#[derive(Clone, Copy, Debug, Default)]
pub struct Lage {
    /// Meter links der Spurmitte
    pub links: f64,
    /// Richtung der Spur
    pub richtung: f64,
    /// Meter bis zum Ende des bekannten Pfads
    pub rest: f64,
    /// Stelle auf dem Pfad in Metern ab dem ersten Stützpunkt
    pub s: f64,
}

/// Anschlüsse, die ebenso gut passen wie der beste. Was deutlich schlechter passt, ist eine Nachbarspur.
fn gleich_gute(wahl: &[(SpurNr, f64)]) -> Vec<SpurNr> {
    let grenze = wahl.first().map_or(0.0, |w| w.1 + if w.1 < 0.05 { 0.1 } else { 0.3 });
    wahl.iter().filter(|a| a.1 < grenze).map(|a| a.0).collect()
}

/// Ein möglicher Weg ab einer Abzweigung
#[derive(Clone)]
struct Weg {
    /// Stücke bis zur ersten richtigen Straße, höchstens über die Strecke `FEST`
    stuecke: Vec<SpurNr>,
    punkte: Vec<Punkt>,
    drehung: f64,
    straffste: f64,
    /// Erste richtige Straße auf diesem Weg
    ziel: Option<SpurNr>,
}

/// So weit wird an einer Abzweigung vorausgeschaut
const VORAUS: f64 = 90.0;
/// So weit gilt eine Entscheidung, danach wird neu geschaut
const FEST: f64 = 40.0;

/// Alle Wege, die mit `start` beginnen, bis zur angegebenen Weite
fn wege(netz: &Netz, start: SpurNr, weite: f64, gemerkt: &mut HashMap<SpurNr, Vec<SpurNr>>) -> Vec<Weg> {
    struct Offen {
        nr: SpurNr,
        weg: f64,
        stuecke: usize,
        w0: f64,
        bisher: Weg,
    }
    let anfang = Weg { stuecke: vec![start], punkte: Vec::new(), drehung: 0.0, straffste: 0.0, ziel: None };
    let mut offen = vec![Offen { nr: start, weg: 0.0, stuecke: 0, w0: netz.bogen(start).bei(0.0).1, bisher: anfang }];
    let mut fertig = Vec::new();
    while let Some(mut o) = offen.pop() {
        let b = netz.bogen(o.nr);
        if netz.ist_strasse(o.nr).is_some() && o.bisher.ziel.is_none() {
            o.bisher.ziel = Some(o.nr);
        }
        let n = (b.laenge / 4.0).ceil().max(1.0) as usize;
        for i in 1..=n {
            let (q, w) = b.bei(i as f64 / n as f64);
            let d = norm(w - o.w0);
            o.bisher.drehung += d;
            o.bisher.straffste = o.bisher.straffste.max(d.abs() / (b.laenge / n as f64).max(1.0));
            o.w0 = w;
            o.bisher.punkte.push(q);
            o.weg += b.laenge / n as f64;
            if o.weg >= weite {
                break;
            }
        }
        // Die Wege teilen sich viele Stücke, jeder Anschluss wird nur einmal gesucht
        let weiter: &[SpurNr] = if o.weg < weite && o.stuecke < 40 {
            gemerkt.entry(o.nr).or_insert_with(|| {
                let (e, w) = b.bei(1.0);
                gleich_gute(&netz.anschluss(&e, w, SPRUNG))
            })
        } else {
            &[]
        };
        if weiter.is_empty() {
            fertig.push(o.bisher);
            if fertig.len() >= 64 {
                break;
            }
            continue;
        }
        for &nr in weiter {
            let mut bisher = o.bisher.clone();
            if o.weg < FEST && bisher.ziel.is_none() {
                bisher.stuecke.push(nr);
            }
            offen.push(Offen { nr, weg: o.weg, stuecke: o.stuecke + 1, w0: o.w0, bisher });
        }
    }
    fertig
}

/// Wählt an einer Stelle mit mehreren Fortsetzungen die, die eindeutig "geradeaus" ist.
fn waehle(netz: &Netz, von: SpurNr, wahl: &[(SpurNr, f64)]) -> Option<Vec<SpurNr>> {
    let nah = gleich_gute(wahl);
    if nah.len() == 1 && netz.ist_strasse(nah[0]).is_some() {
        return Some(nah);
    }
    let herkunft = netz.ist_strasse(von).map(|s| s.art);
    let mut gemerkt = HashMap::new();
    let mut liste: Vec<(f64, Weg)> = nah
        .iter()
        .flat_map(|&nr| wege(netz, nr, VORAUS, &mut gemerkt))
        .map(|p| {
            let mut punkte = p.drehung.abs() * 3.0 + p.straffste * 30.0;
            // Wer auf derselben Straßenart landet, bleibt auf seiner Straße
            if let (Some(a), Some(z)) = (herkunft, p.ziel) {
                if netz.ist_strasse(z).is_some_and(|s| s.art != a) {
                    punkte += 0.35;
                }
                if netz.spuren_gleiche_richtung(z) < netz.spuren_gleiche_richtung(von) {
                    punkte += 0.35;
                }
            }
            (punkte, p)
        })
        .collect();
    liste.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (beste, weg) = liste.first()?;
    // Laufen alle Möglichkeiten gleich weiter, ist die Wahl egal. Sonst muss die beste klar vorn liegen.
    for (andere, w) in &liste[1..] {
        let gleich = weg.punkte.iter().zip(&w.punkte).take(12).all(|(a, b)| a.abstand(b) < 0.8);
        if !gleich && andere - beste < 0.12 {
            return None;
        }
    }
    // Abbiegen ist Sache der Person am Lenkrad
    (weg.drehung.abs() < 0.9 && weg.straffste < 1.0 / 25.0).then(|| weg.stuecke.clone())
}
impl Pfad {
    /// Beginnt auf der nächstgelegenen Spur. `None`, wenn dort keine Spur eindeutig passt.
    pub fn beginnen(netz: &Netz, p: &Punkt, richtung: f64) -> Option<Pfad> {
        let funde = netz.suche(p, richtung, 1.6, 0.21);
        let erster = funde.first()?;
        // An einer Gabelung liegen mehrere Spuren übereinander; die mit der besten Richtung zählt.
        let t = funde
            .iter()
            .filter(|t| t.abstand < erster.abstand + 0.25)
            .min_by(|a, b| a.winkelfehler.abs().total_cmp(&b.winkelfehler.abs()))?;
        let mut pfad = Pfad {
            roh: Vec::new(),
            glatt: Vec::new(),
            richtung: Vec::new(),
            kruemmung: Vec::new(),
            nummern: Vec::new(),
            letzte: t.nr,
            letzte_t: 0.0,
            plan: VecDeque::new(),
            rest_sprung: (0.0, 0.0),
            seit_sprung: 0.0,
            ende: PfadEnde::Offen,
            index: 0,
        };
        let b = netz.bogen(t.nr);
        // Stück hinter dem LKW mitnehmen, damit die Glättung dort stimmt
        pfad.letzte_t = (t.t - HINTEN / b.laenge.max(1.0)).max(0.0);
        let (p0, w0) = b.bei(pfad.letzte_t);
        for i in (1..=GLATT * 2).rev() {
            let d = i as f64 * SCHRITT;
            pfad.roh.push(Punkt { x: p0.x + w0.sin() * d, y: p0.y, z: p0.z + w0.cos() * d });
            pfad.nummern.push(t.nr);
        }
        pfad.roh.push(p0);
        pfad.nummern.push(t.nr);
        pfad.verlaengern(netz, p, 60.0);
        Some(pfad)
    }

    pub fn spur(&self) -> SpurNr {
        self.nummern[self.index.min(self.nummern.len() - 1)]
    }

    /// Letztes Stück des bekannten Wegs
    pub fn letzte(&self) -> SpurNr {
        self.letzte
    }

    fn rest_roh(&self) -> f64 {
        (self.roh.len().saturating_sub(self.index + 1)) as f64 * SCHRITT
    }

    /// Sorgt dafür, dass der Pfad mindestens `weite` Meter nach vorn reicht, soweit die Karte das hergibt.
    pub fn verlaengern(&mut self, netz: &Netz, p: &Punkt, weite: f64) {
        self.index = self.naechster_index(p);
        let mut neu = false;
        while self.ende == PfadEnde::Offen && self.rest_roh() < weite + (GLATT * 2) as f64 * SCHRITT {
            neu = true;
            let b = netz.bogen(self.letzte);
            // Auf dem laufenden Stück weitergehen, bis der nächste Punkt einen Schritt entfernt ist
            let start = *self.roh.last().unwrap();
            let mut t = self.letzte_t;
            let dt = (0.05 / b.laenge).min(1.0);
            // Ein seitlicher Sprung zwischen zwei Stücken läuft sanft aus
            let rest = (1.0 - (self.seit_sprung + SCHRITT) / AUSLAUF).clamp(0.0, 1.0);
            let rest = rest * rest * (3.0 - 2.0 * rest);
            let ort = |t: f64| {
                let q = b.bei(t).0;
                Punkt { x: q.x + self.rest_sprung.0 * rest, y: q.y, z: q.z + self.rest_sprung.1 * rest }
            };
            let mut q = ort(t);
            while t < 1.0 && q.abstand(&start) < SCHRITT {
                t = (t + dt).min(1.0);
                q = ort(t);
            }
            if q.abstand(&start) >= SCHRITT {
                self.letzte_t = t;
                self.seit_sprung += SCHRITT;
                self.roh.push(q);
                self.nummern.push(self.letzte);
                continue;
            }
            // Stück zu Ende: Anschluss suchen
            let (e, w) = b.bei(1.0);
            if self.plan.is_empty() {
                let wahl = netz.anschluss(&e, w, SPRUNG);
                if wahl.is_empty() {
                    self.ende = PfadEnde::Luecke;
                    break;
                }
                self.plan = waehle(netz, self.letzte_strasse(netz), &wahl).unwrap_or_default().into();
            }
            if let Some(nr) = self.plan.pop_front() {
                let a = netz.bogen(nr).bei(0.0).0;
                let alt = (1.0 - self.seit_sprung / AUSLAUF).clamp(0.0, 1.0);
                let alt = alt * alt * (3.0 - 2.0 * alt);
                self.rest_sprung = (e.x - a.x + self.rest_sprung.0 * alt, e.z - a.z + self.rest_sprung.1 * alt);
                self.seit_sprung = 0.0;
                self.letzte = nr;
                self.letzte_t = 0.0;
            } else {
                self.ende = PfadEnde::Kreuzung;
            }
        }
        // Altes Stück abschneiden
        let weg = self.index.saturating_sub((HINTEN / SCHRITT) as usize);
        if weg > 20 {
            self.roh.drain(..weg);
            self.nummern.drain(..weg);
            self.index -= weg;
            neu = true;
        }
        if neu || self.glatt.len() != self.roh.len() {
            self.glaetten();
        }
    }

    fn letzte_strasse(&self, netz: &Netz) -> SpurNr {
        self.nummern.iter().rev().copied().find(|&n| netz.ist_strasse(n).is_some()).unwrap_or(self.letzte)
    }

    /// Die Karte setzt Stücke aneinander, deren Krümmung springt. Ein LKW kann das nicht fahren,
    /// also wird geglättet. Der zweite Durchgang gleicht aus, dass Glätten Kurven nach innen zieht.
    fn glaetten(&mut self) {
        let einmal = |v: &[Punkt]| -> Vec<Punkt> {
            let n = v.len();
            (0..n)
                .map(|i| {
                    let h = GLATT.min(i).min(n - 1 - i);
                    let (mut x, mut y, mut z, mut g) = (0.0, 0.0, 0.0, 0.0);
                    for j in i - h..=i + h {
                        let w = (h + 1) as f64 - (j as f64 - i as f64).abs();
                        x += v[j].x * w;
                        y += v[j].y * w;
                        z += v[j].z * w;
                        g += w;
                    }
                    Punkt { x: x / g, y: y / g, z: z / g }
                })
                .collect()
        };
        let a = einmal(&self.roh);
        let b = einmal(&a);
        self.glatt = a
            .iter()
            .zip(&b)
            .map(|(a, b)| Punkt { x: 2.0 * a.x - b.x, y: a.y, z: 2.0 * a.z - b.z })
            .collect();
        let n = self.glatt.len();
        self.richtung = (0..n)
            .map(|i| {
                let (a, b) = (&self.glatt[i.saturating_sub(1)], &self.glatt[(i + 1).min(n - 1)]);
                winkel(b.x - a.x, b.z - a.z)
            })
            .collect();
        let roh: Vec<f64> = (0..n)
            .map(|i| {
                let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
                let weg = self.glatt[a].abstand(&self.glatt[i]) + self.glatt[i].abstand(&self.glatt[b]);
                norm(self.richtung[b] - self.richtung[a]) / weg.max(0.5)
            })
            .collect();
        self.kruemmung = (0..n)
            .map(|i| {
                let (a, b) = (i.saturating_sub(2), (i + 3).min(n));
                roh[a..b].iter().sum::<f64>() / (b - a) as f64
            })
            .collect();
    }

    fn naechster_index(&self, p: &Punkt) -> usize {
        let von = self.index.saturating_sub(10);
        let bis = (self.index + 40).min(self.roh.len());
        (von..bis)
            .min_by(|&a, &b| self.roh[a].abstand(p).total_cmp(&self.roh[b].abstand(p)))
            .unwrap_or(self.index)
    }

    pub fn lage(&self, p: &Punkt) -> Lage {
        let v = if self.glatt.len() == self.roh.len() { &self.glatt } else { &self.roh };
        let n = v.len();
        if n < 2 {
            return Lage::default();
        }
        let nah = self.naechster_index(p);
        let mut beste = (f64::MAX, 0usize, 0.0f64);
        for i in nah.saturating_sub(2)..(nah + 2).min(n - 1) {
            let (a, b) = (&v[i], &v[i + 1]);
            let (dx, dz) = (b.x - a.x, b.z - a.z);
            let l2 = (dx * dx + dz * dz).max(1e-9);
            let u = (((p.x - a.x) * dx + (p.z - a.z) * dz) / l2).clamp(0.0, 1.0);
            let d = (a.x + u * dx - p.x).hypot(a.z + u * dz - p.z);
            if d < beste.0 {
                beste = (d, i, u);
            }
        }
        let (_, i, u) = beste;
        let w = self.richtung[i] + u * norm(self.richtung[i + 1] - self.richtung[i]);
        let (qx, qz) = (v[i].x + u * (v[i + 1].x - v[i].x), v[i].z + u * (v[i + 1].z - v[i].z));
        Lage {
            // links der Fahrtrichtung w liegt (-cos w, sin w)
            links: -(p.x - qx) * w.cos() + (p.z - qz) * w.sin(),
            richtung: norm(w),
            rest: ((n - 1 - i) as f64 - u) * SCHRITT,
            s: (i as f64 + u) * SCHRITT,
        }
    }

    /// Krümmung an der Stelle `s`, zwischen den Stützpunkten gemittelt
    pub fn kruemmung(&self, s: f64) -> f64 {
        let n = self.kruemmung.len();
        if n < 2 {
            return 0.0;
        }
        let f = (s / SCHRITT).clamp(0.0, (n - 1) as f64);
        let i = (f as usize).min(n - 2);
        self.kruemmung[i] + (f - i as f64) * (self.kruemmung[i + 1] - self.kruemmung[i])
    }

    /// Stärkste Krümmung zwischen zwei Stellen
    pub fn staerkste_kruemmung(&self, von: f64, bis: f64) -> f64 {
        let i = |s: f64| ((s / SCHRITT).max(0.0) as usize).min(self.kruemmung.len().saturating_sub(1));
        self.kruemmung.get(i(von)..=i(bis.max(von))).unwrap_or(&[]).iter().fold(0.0, |m: f64, k| m.max(k.abs()))
    }

    /// Ungeglättete Spurmitte, zum Messen in der Simulation
    pub fn stuetzpunkte(&self) -> &[Punkt] {
        &self.roh
    }
}
