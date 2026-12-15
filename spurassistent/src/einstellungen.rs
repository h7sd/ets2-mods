//! Liest `spurassistent.ini`. Fehlt die Datei oder eine Zeile, gelten die Vorgaben.

use crate::regler;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taste {
    pub code: i32,
    pub strg: bool,
    pub alt: bool,
    pub umschalt: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Einstellungen {
    pub taste: Option<Taste>,
    /// Knopf am Lenkrad, gezählt wie in Windows ab 1. 0 heißt keiner.
    pub lenkradknopf: u32,
    pub knoepfe_melden: bool,
    /// 0 bis 100
    pub lautstaerke: u32,
    pub aufzeichnung: bool,
    /// Ohne Tastendruck eingeschaltet, sobald die Karte gelesen ist
    pub gleich_an: bool,
    pub regler: regler::Einstellungen,
}

impl Default for Einstellungen {
    fn default() -> Self {
        Einstellungen {
            taste: taste("F8"),
            lenkradknopf: 0,
            knoepfe_melden: false,
            lautstaerke: 40,
            aufzeichnung: false,
            gleich_an: false,
            regler: regler::Einstellungen::default(),
        }
    }
}

pub fn taste(text: &str) -> Option<Taste> {
    let mut t = Taste { code: 0, strg: false, alt: false, umschalt: false };
    for teil in text.split('+').map(|s| s.trim().to_lowercase()) {
        match teil.as_str() {
            "strg" | "ctrl" => t.strg = true,
            "alt" => t.alt = true,
            "umschalt" | "shift" => t.umschalt = true,
            _ => {
                let zahl = |vorne: &str| teil.strip_prefix(vorne).and_then(|z| z.parse::<i32>().ok());
                t.code = match teil.as_str() {
                    "einfg" => 0x2D,
                    "entf" => 0x2E,
                    "pos1" => 0x24,
                    "ende" => 0x23,
                    "bildauf" => 0x21,
                    "bildab" => 0x22,
                    "rollen" => 0x91,
                    "pause" => 0x13,
                    _ if zahl("num").is_some_and(|n| (0..=9).contains(&n)) => 0x60 + zahl("num")?,
                    _ if zahl("f").is_some_and(|n| (1..=24).contains(&n)) => 0x6F + zahl("f")?,
                    _ => match teil.as_bytes() {
                        [c] if c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as i32,
                        _ => return None,
                    },
                }
            }
        }
    }
    (t.code != 0).then_some(t)
}

/// Liefert die Einstellungen und Hinweise zu Zeilen, die nicht verstanden wurden
pub fn lesen(text: &str) -> (Einstellungen, Vec<String>) {
    let mut e = Einstellungen::default();
    let mut hinweise = Vec::new();
    for zeile in text.trim_start_matches('\u{feff}').lines() {
        let zeile = zeile.split(['#', ';']).next().unwrap_or("").trim();
        if zeile.is_empty() || zeile.starts_with('[') {
            continue;
        }
        let Some((name, wert)) = zeile.split_once('=').map(|(a, b)| (a.trim(), b.trim())) else {
            hinweise.push(format!("Zeile ohne = übergangen: {zeile}"));
            continue;
        };
        let zahl = wert.replace(',', ".").parse::<f64>().ok().filter(|z| z.is_finite());
        let schalter = match wert.to_lowercase().as_str() {
            "1" | "ja" | "an" => Some(true),
            "0" | "nein" | "aus" => Some(false),
            _ => None,
        };
        let bereich = |ziel: &mut f64, von: f64, bis: f64| zahl.map(|z| *ziel = z.clamp(von, bis));
        let gut = match name {
            "taste" if wert == "0" => Some(e.taste = None),
            "taste" => taste(wert).map(|t| e.taste = Some(t)),
            "lenkradknopf" => zahl.filter(|z| (0.0..=32.0).contains(z)).map(|z| e.lenkradknopf = z as u32),
            "knoepfe_melden" => schalter.map(|s| e.knoepfe_melden = s),
            "lautstaerke" => zahl.map(|z| e.lautstaerke = z.clamp(0.0, 100.0) as u32),
            "aufzeichnung" => schalter.map(|s| e.aufzeichnung = s),
            "gleich_an" => schalter.map(|s| e.gleich_an = s),
            "straffheit" => bereich(&mut e.regler.straffheit, 0.5, 1.6),
            "versatz" => bereich(&mut e.regler.versatz, -0.8, 0.8),
            "kurvenausgleich" => schalter.map(|s| e.regler.kurvenausgleich = s),
            "automatisch_weiter" => schalter.map(|s| e.regler.automatisch_weiter = s),
            "ab_kmh" => bereich(&mut e.regler.ab_kmh, 10.0, 80.0),
            "uebernahme" => bereich(&mut e.regler.uebernahme, 0.3, 4.0),
            "bremse_gibt_ab" => schalter.map(|s| e.regler.bremse_gibt_ab = s),
            "blinker_gibt_ab" => schalter.map(|s| e.regler.blinker_gibt_ab = s),
            _ => None,
        };
        if gut.is_none() {
            hinweise.push(format!("nicht verstanden, Vorgabe bleibt: {zeile}"));
        }
    }
    (e, hinweise)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasten() {
        assert_eq!(taste("F8").unwrap().code, 0x77);
        assert_eq!(taste("Num5").unwrap().code, 0x65);
        assert_eq!(taste("l").unwrap().code, 'L' as i32);
        let t = taste("Strg + Umschalt + F12").unwrap();
        assert!(t.strg && t.umschalt && !t.alt && t.code == 0x7B);
        assert!(taste("Quatsch").is_none() && taste("Strg").is_none() && taste("").is_none() && taste("ä").is_none());
    }

    #[test]
    fn datei() {
        let (e, h) = lesen("\u{feff}; Kommentar\ntaste = K\nversatz = 0,25 # rechts\nab_kmh=500\nquark = 3\nstraffheit = viel\n");
        assert_eq!(e.taste.unwrap().code, 'K' as i32);
        assert_eq!((e.regler.versatz, e.regler.ab_kmh, e.regler.straffheit), (0.25, 80.0, 1.0));
        assert_eq!(h.len(), 2);
    }

    #[test]
    fn mitgelieferte_datei_entspricht_den_vorgaben() {
        let (e, h) = lesen(include_str!("../spurassistent.ini"));
        assert_eq!((e, h), (Einstellungen::default(), Vec::new()));
    }
}
