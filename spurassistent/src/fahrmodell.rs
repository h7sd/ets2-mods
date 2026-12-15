//! Nachgebildeter LKW mit Auflieger, nur für Simulation und Probelauf.

use crate::karte::{norm, Punkt};
use crate::regler::{Masse, Messung};
use std::collections::VecDeque;

/// Ein Bild bei 60 Bildern je Sekunde
pub const DT: f64 = 1.0 / 60.0;

pub struct Zufall(pub u64);

impl Zufall {
    pub fn naechste(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn zwischen(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.naechste()
    }
}

/// Eigenschaften, die der Assistent nicht kennt und selbst herausfinden muss
#[derive(Clone, Copy)]
pub struct Lkw {
    pub masse: Masse,
    /// Radeinschlag bei vollem Lenkeinschlag
    pub einschlag: f64,
    /// Kehrwert der Reifensteifigkeit vorn und hinten, rad je m/s²
    pub schlupf_vorn: f64,
    pub schlupf_hinten: f64,
    /// Bilder, bis ein gesendeter Wert im Spiel ankommt
    pub verzug: usize,
    /// Zeitkonstante der Lenkung in Sekunden
    pub traeg: f64,
    /// Seitenwind als Querbeschleunigung
    pub wind: f64,
}

impl Lkw {
    pub fn normal() -> Self {
        Lkw {
            masse: Masse { vorderachse: 1.4, hinterachse: -2.4, auflieger: 7.8 },
            einschlag: 0.70,
            schlupf_vorn: 0.010,
            schlupf_hinten: 0.007,
            verzug: 2,
            traeg: 0.10,
            wind: 0.0,
        }
    }
    pub fn zufaellig(z: &mut Zufall) -> Self {
        Lkw {
            masse: Masse {
                vorderachse: 1.4,
                hinterachse: -z.zwischen(2.1, 3.4),
                auflieger: if z.naechste() < 0.15 { 0.0 } else { z.zwischen(6.0, 9.0) },
            },
            einschlag: z.zwischen(0.45, 0.95),
            schlupf_vorn: z.zwischen(0.007, 0.016),
            schlupf_hinten: z.zwischen(0.005, 0.009),
            verzug: 1 + (z.naechste() * 3.0) as usize,
            traeg: z.zwischen(0.03, 0.18),
            wind: z.zwischen(-0.25, 0.25),
        }
    }
}

pub struct Fahrt {
    pub lkw: Lkw,
    pub ort: Punkt,
    pub richtung: f64,
    pub tempo: f64,
    pub quer: f64,
    pub gier: f64,
    pub lenkung: f64,
    pub auflieger: f64,
    pub leitung: VecDeque<f64>,
    /// Dauer eines Bilds in Sekunden
    pub dt: f64,
}

impl Fahrt {
    pub fn neu(lkw: Lkw, hinterachse: Punkt, richtung: f64, tempo: f64) -> Self {
        let h = lkw.masse.hinterachse;
        let (s, c) = richtung.sin_cos();
        Fahrt {
            ort: Punkt { x: hinterachse.x + s * h, y: hinterachse.y, z: hinterachse.z + c * h },
            lkw,
            richtung,
            tempo,
            quer: 0.0,
            gier: 0.0,
            lenkung: 0.0,
            auflieger: richtung,
            leitung: VecDeque::new(),
            dt: DT,
        }
    }

    /// Versetzt den Zug in die gleichmäßige Fahrt durch eine Kurve und liefert die Lenkung dafür
    pub fn eingefahren(&mut self, kruemmung: f64) -> f64 {
        let (l, v) = (self.lkw.masse.radstand(), self.tempo);
        let a = kruemmung * v * v;
        self.gier = kruemmung * v;
        self.quer = v * (0.55 * l * kruemmung - self.lkw.schlupf_hinten * a);
        self.lenkung = (l * kruemmung + (self.lkw.schlupf_vorn - self.lkw.schlupf_hinten) * a) / self.lkw.einschlag;
        self.auflieger = self.richtung - (self.lkw.masse.auflieger * kruemmung).clamp(-0.9, 0.9).asin();
        self.leitung.extend(std::iter::repeat_n(self.lenkung, self.lkw.verzug));
        self.lenkung
    }

    pub fn stelle(&self, vorn: f64) -> Punkt {
        let (s, c) = self.richtung.sin_cos();
        Punkt { x: self.ort.x - s * vorn, y: self.ort.y, z: self.ort.z - c * vorn }
    }

    /// Mitte der Aufliegerachsen
    pub fn heck(&self) -> Option<Punkt> {
        (self.lkw.masse.auflieger > 0.0).then(|| {
            let k = self.stelle(self.lkw.masse.hinterachse + 0.6);
            let (s, c) = self.auflieger.sin_cos();
            Punkt { x: k.x + s * self.lkw.masse.auflieger, y: k.y, z: k.z + c * self.lkw.masse.auflieger }
        })
    }

    /// Ein Bild weiter. `eingang` ist die Summe aus Person und Assistent.
    pub fn schritt(&mut self, eingang: f64, beschleunigung: f64) {
        self.leitung.push_back(eingang);
        let an = if self.leitung.len() > self.lkw.verzug { self.leitung.pop_front().unwrap() } else { 0.0 };
        const TEILE: usize = 8;
        let dt = self.dt / TEILE as f64;
        let l = self.lkw.masse.radstand();
        // Einspurmodell mit Schwerpunkt in der Nähe der Vorderachse
        let (lv, lh) = (0.45 * l, 0.55 * l);
        for _ in 0..TEILE {
            self.lenkung += (an.clamp(-1.0, 1.0) - self.lenkung) * (dt / self.lkw.traeg).min(1.0);
            let rad = self.lenkung * self.lkw.einschlag;
            self.tempo = (self.tempo + beschleunigung * dt).max(0.5);
            let v = self.tempo.max(3.0);
            // Querkraft je Achse in m/s² (auf die jeweilige Achslast bezogen)
            let av = ((rad - (self.quer + lv * self.gier) / v) / self.lkw.schlupf_vorn).clamp(-7.0, 7.0);
            let ah = ((lh * self.gier - self.quer) / v / self.lkw.schlupf_hinten).clamp(-7.0, 7.0);
            let (fv, fh) = (av * lh / l, ah * lv / l);
            let traegheit = lv * lh * 1.1;
            self.quer += (fv + fh + self.lkw.wind - v * self.gier) * dt;
            self.gier += ((fv * lv - fh * lh) / traegheit) * dt;
            self.richtung = norm(self.richtung + self.gier * dt);
            // Ursprung des Modells liegt bei 0, der Schwerpunkt bei `sp` davor
            let sp = self.lkw.masse.vorderachse - lv;
            let quer = self.quer - sp * self.gier;
            let (s, c) = self.richtung.sin_cos();
            self.ort.x += (-s * self.tempo - c * quer) * dt;
            self.ort.z += (-c * self.tempo + s * quer) * dt;
            if self.lkw.masse.auflieger > 0.0 {
                self.auflieger +=
                    norm(self.richtung - self.auflieger).sin() * self.tempo / self.lkw.masse.auflieger * dt;
            }
        }
    }

    pub fn messung(&self, eingang: f64, z: &mut Zufall) -> Messung {
        Messung {
            dt: self.dt,
            ort: self.ort,
            richtung: norm(self.richtung + z.zwischen(-2e-4, 2e-4)),
            tempo: self.tempo,
            gierrate: self.gier + z.zwischen(-1e-3, 1e-3),
            lenkung_eingang: eingang,
            lenkung_wirksam: self.lenkung,
            radwinkel: self.lenkung * self.lkw.einschlag,
            bremse: 0.0,
            blinker: false,
        }
    }
}
