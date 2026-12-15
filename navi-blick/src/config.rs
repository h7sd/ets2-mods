//! The file `navi-blick.ini`: settings at the top, below them one saved view per truck.

use crate::pilot::{Settings, View};

pub const FILE_NAME: &str = "navi-blick.ini";

pub const DEFAULT_TEXT: &str = "\
; Navi-Blick: moves the camera to the sat nav display
; Changes apply as soon as you save the file, even while the game is running.

; Key for the move to the display and back.
; Possible are letters and digits (also Ö, Ä, Ü), F1 to F24, Num0 to Num9,
; Space, Tab, Insert, Delete, Home, End, PageUp, PageDown, Mouse3, Mouse4, Mouse5.
; You can put Ctrl+, Alt+ or Shift+ in front.
key = P

; Saves the current view as the display view for the truck you are sitting in.
save = Alt+P

; Duration of the move in seconds (0.3 to 3).
duration = 0.9

; Zoom in at the display: yes or no.
zoom = yes
";

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub toggle_key: String,
    pub save_key: String,
    pub settings: Settings,
    pub views: Vec<(String, View)>,
    /// Lines the plugin could not make sense of.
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
                c.problems.push(format!("line not understood: {line}"));
                continue;
            };
            let known = match (&mut section, key.as_str()) {
                (Some(s), "side" | "seite") => number(value, -250.0, 250.0).map(|n| s.1 = Some(n)),
                (Some(s), "height" | "hoehe" | "höhe") => number(value, -90.0, 90.0).map(|n| s.2 = Some(n)),
                (None, "key" | "taste") if !value.is_empty() => Some(c.toggle_key = value.into()),
                (None, "save" | "speichern") if !value.is_empty() => Some(c.save_key = value.into()),
                (None, "duration" | "dauer") => number(value, 0.3, 3.0).map(|n| c.settings.duration = n),
                (None, "zoom") => yes_or_no(value).map(|z| c.settings.zoom = z),
                _ => None,
            };
            if known.is_none() {
                c.problems.push(format!("line not understood: {line}"));
            }
        }
        c.finish(section);
        c
    }

    fn finish(&mut self, section: Option<(String, Option<f64>, Option<f64>)>) {
        match section {
            Some((name, Some(yaw), Some(pitch))) => self.views.push((name, View { yaw, pitch })),
            Some((name, ..)) => self.problems.push(format!("the view for {name} is incomplete")),
            None => {}
        }
    }

    pub fn view(&self, truck: &str) -> Option<View> {
        self.views.iter().rev().find(|(name, _)| name == truck).map(|(_, view)| *view)
    }
}

/// Enters the view for a truck. Everything else in the file stays as it is.
pub fn with_view(text: &str, truck: &str, view: View) -> String {
    let mut lines = vec![];
    let mut skipping = false;
    for line in text.lines() {
        if let Some(name) = section_name(line.trim()) {
            skipping = name == truck;
        }
        // Comments and empty lines in the old section belong to the user.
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
    out + &format!("[{truck}]\r\nside = {:.2}\r\nheight = {:.2}\r\n", view.yaw, view.pitch)
}

/// Name of the truck in a form that fits into a line in square brackets.
pub fn truck_key(id: &str) -> String {
    let id = id.strip_prefix("vehicle.").unwrap_or(id);
    let key: String = id.chars().filter(|c| !c.is_control() && !"[];#=".contains(*c)).take(80).collect();
    let key = key.trim();
    if key.is_empty() { "truck".into() } else { key.into() }
}

/// Reads UTF-8 with and without a byte order mark. Older editors store Ö in a single byte.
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
        let text = DEFAULT_TEXT.replace("key = P", "key = Ö ").replace("0.9", "1,2");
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
        assert!(c.contains("; Duration of the move"), "comments have to stay");
    }

    #[test]
    fn own_comments_in_a_section_survive() {
        let text = "key = K\n[a]\n; my favourite view\nside = 1\nheight = 2\n\n[b]\nside = 3\nheight = 4\n";
        let new = with_view(text, "a", View { yaw: 5.0, pitch: 6.0 });
        assert!(new.contains("my favourite view"));
        let c = Config::parse(&new);
        assert_eq!(c.view("a"), Some(View { yaw: 5.0, pitch: 6.0 }));
        assert_eq!(c.view("b"), Some(View { yaw: 3.0, pitch: 4.0 }));
        assert!(c.problems.is_empty(), "{:?}", c.problems);
    }

    /// Files written by versions up to 0.1.1 have German names in them.
    #[test]
    fn older_files_still_work() {
        let old = "taste = K\nspeichern = Strg+K\ndauer = 1.5\nzoom = nein\n\n[a]\nseite = -30.00\nhoehe = -12.00\n";
        let c = Config::parse(old);
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!((c.toggle_key.as_str(), c.save_key.as_str()), ("K", "Strg+K"));
        assert_eq!((c.settings.duration, c.settings.zoom), (1.5, false));
        assert_eq!(c.view("a"), Some(View { yaw: -30.0, pitch: -12.0 }));
        let c = Config::parse(&with_view(old, "b", View { yaw: 1.0, pitch: 2.0 }));
        assert_eq!((c.views.len(), c.problems.len()), (2, 0));
    }

    #[test]
    fn mistakes_are_named_and_harmless() {
        let c = Config::parse("key =\nduration = fast\nzoom = maybe\nhello\n[a]\nside = 1\n");
        assert_eq!(c.problems.len(), 5, "{:?}", c.problems);
        assert_eq!((c.toggle_key.as_str(), c.settings.duration, c.settings.zoom), ("P", 0.9, true));
        assert_eq!(Config::parse("duration = 99").settings.duration, 3.0);
        assert_eq!(Config::parse("duration = NaN").settings.duration, 0.9);
    }

    #[test]
    fn all_common_encodings() {
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain("key = Ö".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let marked: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain("key = Ö".bytes()).collect();
        for bytes in ["key = Ö".as_bytes(), &marked, &wide, b"key = \xD6"] {
            assert_eq!(Config::parse(&decode(bytes)).toggle_key, "Ö");
        }
    }

    #[test]
    fn truck_names_fit_into_the_file() {
        assert_eq!(truck_key("vehicle.scania.s_2016"), "scania.s_2016");
        assert_eq!(truck_key("a]\r\n[b"), "ab");
        assert_eq!(truck_key(""), "truck");
    }
}
