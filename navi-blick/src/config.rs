//! Die Datei `navi-blick.ini`: Einstellungen oben, darunter ein gespeicherter Blick pro LKW.

use crate::pilot::{Settings, View};

pub const FILE_NAME: &str = "navi-blick.ini";

pub const DEFAULT_TEXT: &str = "\
; Navi-Blick: Kamerafahrt aufs Navi-Display
; Änderungen gelten sofort nach dem Speichern, auch während das Spiel läuft.

; Taste für die Fahrt zum Display und zurück.
; Möglich sind Buchstaben und Ziffern (auch Ö, Ä, Ü), F1 bis F24, Num0 bis Num9,
; Leertaste, Tab, Einfg, Entf, Pos1, Ende, BildAuf, BildAb, Maus3, Maus4, Maus5.
; Davor darf Strg+, Alt+ oder Umschalt+ stehen.
taste = P

; Speichert den jetzigen Blick als Display-Blick für den LKW, in dem du sitzt.
speichern = Alt+P

; Dauer der Fahrt in Sekunden (0.3 bis 3).
dauer = 0.9

; Am Display heranzoomen: ja oder nein.
zoom = ja
";

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub toggle_key: String,
    pub save_key: String,
    pub settings: Settings,
    pub views: Vec<(String, View)>,
    /// Zeilen, mit denen das Plugin nichts anfangen konnte.
    pub problems: Vec<String>,
}

impl Config {
    pub fn parse(text: &str) -> Self {
        let mut c = Config {
            toggle_key: "P".into(),
            save_key: "Alt+P".into(),
            settings: Settings { duration: 0.9, zoom: true },
            views: vec![],
            problems: vec![],
        };
        let mut section: Option<(String, Option<f64>, Option<f64>)> = None;
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with([';', '#']) {
                continue;
            }
            if let Some(name) = section_name(line) {
                c.finish(section.replace((name.to_string(), None, None)));
                continue;
            }
            let Some((key, value)) = line.split_once('=').map(|(k, v)| (k.trim().to_lowercase(), v.trim())) else {
                c.problems.push(format!("Zeile nicht verstanden: {line}"));
                continue;
            };
            let known = match (&mut section, key.as_str()) {
                (Some(s), "seite") => number(value, -250.0, 250.0).map(|n| s.1 = Some(n)),
                (Some(s), "hoehe" | "höhe") => number(value, -90.0, 90.0).map(|n| s.2 = Some(n)),
                (None, "taste") if !value.is_empty() => Some(c.toggle_key = value.into()),
                (None, "speichern") if !value.is_empty() => Some(c.save_key = value.into()),
                (None, "dauer") => number(value, 0.3, 3.0).map(|n| c.settings.duration = n),
                (None, "zoom") => yes_or_no(value).map(|z| c.settings.zoom = z),
                _ => None,
            };
            if known.is_none() {
                c.problems.push(format!("Zeile nicht verstanden: {line}"));
            }
        }
        c.finish(section);
        c
    }

    fn finish(&mut self, section: Option<(String, Option<f64>, Option<f64>)>) {
        match section {
            Some((name, Some(yaw), Some(pitch))) => self.views.push((name, View { yaw, pitch })),
            Some((name, ..)) => self.problems.push(format!("Blick für {name} ist unvollständig")),
            None => {}
        }
    }

    pub fn view(&self, truck: &str) -> Option<View> {
        self.views.iter().rev().find(|(name, _)| name == truck).map(|(_, view)| *view)
    }
}

/// Trägt den Blick für einen LKW ein. Alles andere in der Datei bleibt, wie es ist.
pub fn with_view(text: &str, truck: &str, view: View) -> String {
    let mut lines = vec![];
    let mut skipping = false;
    for line in text.lines() {
        if let Some(name) = section_name(line.trim()) {
            skipping = name == truck;
        }
        // Kommentare und Leerzeilen im alten Abschnitt gehören dem Nutzer.
        let own = line.trim();
        if !skipping || own.starts_with([';', '#']) {
            lines.push(line);
        }
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let mut out = lines.join("\r\n");
    if !out.is_empty() {
        out.push_str("\r\n\r\n");
    }
    out + &format!("[{truck}]\r\nseite = {:.2}\r\nhoehe = {:.2}\r\n", view.yaw, view.pitch)
}

/// Name des LKW so, dass er in eine Zeile in eckigen Klammern passt.
pub fn truck_key(id: &str) -> String {
    let id = id.strip_prefix("vehicle.").unwrap_or(id);
    let key: String = id.chars().filter(|c| !c.is_control() && !"[];#=".contains(*c)).take(80).collect();
    let key = key.trim();
    if key.is_empty() { "lkw".into() } else { key.into() }
}

/// Liest UTF-8 mit und ohne Kennung. Ältere Editoren speichern Ö in einem einzelnen Byte.
pub fn decode(bytes: &[u8]) -> String {
    let wide = |order: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|b| order([b[0], b[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        _ => {
            let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
            match std::str::from_utf8(bytes) {
                Ok(text) => text.into(),
                Err(_) => bytes.iter().map(|b| *b as char).collect(),
            }
        }
    }
}

fn section_name(line: &str) -> Option<&str> {
    line.strip_prefix('[')?.strip_suffix(']').map(str::trim)
}

fn number(text: &str, min: f64, max: f64) -> Option<f64> {
    let n: f64 = text.replace(',', ".").parse().ok()?;
    n.is_finite().then(|| n.clamp(min, max))
}

fn yes_or_no(text: &str) -> Option<bool> {
    match text.to_lowercase().as_str() {
        "ja" | "an" | "1" | "yes" | "true" => Some(true),
        "nein" | "aus" | "0" | "no" | "false" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_file_is_understood() {
        let c = Config::parse(DEFAULT_TEXT);
        assert_eq!(c, Config::parse(""));
        assert_eq!((c.toggle_key.as_str(), c.save_key.as_str()), ("P", "Alt+P"));
        assert!(c.problems.is_empty() && c.views.is_empty());
    }

    #[test]
    fn saves_one_view_per_truck() {
        let text = DEFAULT_TEXT.replace("taste = P", "taste = Ö ").replace("0.9", "1,2");
        let a = with_view(&text, "scania.s_2016", View { yaw: -33.257, pitch: -18.0 });
        let b = with_view(&a, "volvo.fh_2024", View { yaw: -28.0, pitch: -15.5 });
        let c = with_view(&b, "scania.s_2016", View { yaw: -40.0, pitch: -20.0 });
        let parsed = Config::parse(&c);
        assert_eq!(parsed.problems, Vec::<String>::new());
        assert_eq!(parsed.views.len(), 2);
        assert_eq!(parsed.view("scania.s_2016"), Some(View { yaw: -40.0, pitch: -20.0 }));
        assert_eq!(parsed.view("volvo.fh_2024"), Some(View { yaw: -28.0, pitch: -15.5 }));
        assert_eq!(parsed.view("man.tgx"), None);
        assert_eq!((parsed.toggle_key.as_str(), parsed.settings.duration), ("Ö", 1.2));
        assert!(c.contains("; Dauer der Fahrt"), "Kommentare müssen bleiben");
    }

    #[test]
    fn own_comments_in_a_section_survive() {
        let text = "taste = K\n[a]\n; mein Lieblingsblick\nseite = 1\nhoehe = 2\n\n[b]\nseite = 3\nhoehe = 4\n";
        let new = with_view(text, "a", View { yaw: 5.0, pitch: 6.0 });
        assert!(new.contains("mein Lieblingsblick"));
        let c = Config::parse(&new);
        assert_eq!(c.view("a"), Some(View { yaw: 5.0, pitch: 6.0 }));
        assert_eq!(c.view("b"), Some(View { yaw: 3.0, pitch: 4.0 }));
        assert!(c.problems.is_empty(), "{:?}", c.problems);
    }

    #[test]
    fn mistakes_are_named_and_harmless() {
        let c = Config::parse("taste =\ndauer = schnell\nzoom = vielleicht\nhallo\n[a]\nseite = 1\n");
        assert_eq!(c.problems.len(), 5, "{:?}", c.problems);
        assert_eq!((c.toggle_key.as_str(), c.settings.duration, c.settings.zoom), ("P", 0.9, true));
        assert_eq!(Config::parse("dauer = 99").settings.duration, 3.0);
        assert_eq!(Config::parse("dauer = NaN").settings.duration, 0.9);
    }

    #[test]
    fn all_common_encodings() {
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain("taste = Ö".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let marked: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain("taste = Ö".bytes()).collect();
        for bytes in ["taste = Ö".as_bytes(), &marked, &wide, b"taste = \xD6"] {
            assert_eq!(Config::parse(&decode(bytes)).toggle_key, "Ö");
        }
    }

    #[test]
    fn truck_names_fit_into_the_file() {
        assert_eq!(truck_key("vehicle.scania.s_2016"), "scania.s_2016");
        assert_eq!(truck_key("a]\r\n[b"), "ab");
        assert_eq!(truck_key(""), "lkw");
    }
}
