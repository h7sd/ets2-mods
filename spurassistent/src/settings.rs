//! Reads `spurassistent.ini`. If the file or a line is missing, the defaults apply. The German names of
//! older versions still work.

use crate::controller;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub code: i32,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub key: Option<Key>,
    /// Button on the steering wheel, counted from 1 as in Windows. 0 means none.
    pub wheel_button: u32,
    pub report_buttons: bool,
    /// 0 to 100
    pub volume: u32,
    pub recording: bool,
    /// Switched on without a key press as soon as the map has been read
    pub on_at_start: bool,
    pub controller: controller::Settings,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            key: key("F8"),
            wheel_button: 0,
            report_buttons: false,
            volume: 40,
            recording: false,
            on_at_start: false,
            controller: controller::Settings::default(),
        }
    }
}

pub fn key(text: &str) -> Option<Key> {
    let mut t = Key { code: 0, ctrl: false, alt: false, shift: false };
    for part in text.split('+').map(|s| s.trim().to_lowercase()) {
        match part.as_str() {
            "ctrl" | "strg" => t.ctrl = true,
            "alt" => t.alt = true,
            "shift" | "umschalt" => t.shift = true,
            _ => {
                let number = |prefix: &str| part.strip_prefix(prefix).and_then(|z| z.parse::<i32>().ok());
                t.code = match part.as_str() {
                    "insert" | "einfg" => 0x2D,
                    "delete" | "entf" => 0x2E,
                    "home" | "pos1" => 0x24,
                    "end" | "ende" => 0x23,
                    "pageup" | "bildauf" => 0x21,
                    "pagedown" | "bildab" => 0x22,
                    "scrolllock" | "rollen" => 0x91,
                    "pause" => 0x13,
                    _ if number("num").is_some_and(|n| (0..=9).contains(&n)) => 0x60 + number("num")?,
                    _ if number("f").is_some_and(|n| (1..=24).contains(&n)) => 0x6F + number("f")?,
                    _ => match part.as_bytes() {
                        [c] if c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as i32,
                        _ => return None,
                    },
                }
            }
        }
    }
    (t.code != 0).then_some(t)
}

/// Returns the settings and hints about lines that were not understood
pub fn read_in(text: &str) -> (Settings, Vec<String>) {
    let mut e = Settings::default();
    let mut hints = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.split(['#', ';']).next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with('[') {
            continue;
        }
        let Some((name, value)) = line.split_once('=').map(|(a, b)| (a.trim(), b.trim())) else {
            hints.push(format!("line without = skipped: {line}"));
            continue;
        };
        let number = value.replace(',', ".").parse::<f64>().ok().filter(|z| z.is_finite());
        let switch = match value.to_lowercase().as_str() {
            "1" | "yes" | "on" | "ja" | "an" => Some(true),
            "0" | "no" | "off" | "nein" | "aus" => Some(false),
            _ => None,
        };
        let range = |goal: &mut f64, low: f64, high: f64| number.map(|z| *goal = z.clamp(low, high));
        let good = match name {
            "key" | "taste" if value == "0" => Some(e.key = None),
            "key" | "taste" => key(value).map(|t| e.key = Some(t)),
            "wheel_button" | "lenkradknopf" => number.filter(|z| (0.0..=32.0).contains(z)).map(|z| e.wheel_button = z as u32),
            "report_buttons" | "knoepfe_melden" => switch.map(|s| e.report_buttons = s),
            "volume" | "lautstaerke" => number.map(|z| e.volume = z.clamp(0.0, 100.0) as u32),
            "recording" | "aufzeichnung" => switch.map(|s| e.recording = s),
            "on_at_start" | "gleich_an" => switch.map(|s| e.on_at_start = s),
            "stiffness" | "straffheit" => range(&mut e.controller.stiffness, 0.5, 1.6),
            "offset" | "versatz" => range(&mut e.controller.offset, -0.8, 0.8),
            "corner_compensation" | "kurvenausgleich" => switch.map(|s| e.controller.corner_compensation = s),
            "auto_resume" | "automatisch_weiter" => switch.map(|s| e.controller.auto_resume = s),
            "from_kmh" | "ab_kmh" => range(&mut e.controller.from_kmh, 10.0, 80.0),
            "takeover" | "uebernahme" => range(&mut e.controller.takeover, 0.3, 4.0),
            "brake_hands_over" | "bremse_gibt_ab" => switch.map(|s| e.controller.brake_hands_over = s),
            "indicator_hands_over" | "blinker_gibt_ab" => switch.map(|s| e.controller.indicator_hands_over = s),
            _ => None,
        };
        if good.is_none() {
            hints.push(format!("not understood, the default stays: {line}"));
        }
    }
    (e, hints)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert_eq!(key("F8").unwrap().code, 0x77);
        assert_eq!(key("Num5").unwrap().code, 0x65);
        assert_eq!(key("l").unwrap().code, 'L' as i32);
        let t = key("Ctrl + Shift + F12").unwrap();
        assert!(t.ctrl && t.shift && !t.alt && t.code == 0x7B);
        assert!(key("Nonsense").is_none() && key("Strg").is_none() && key("").is_none() && key("ä").is_none());
    }

    #[test]
    fn file() {
        let (e, h) = read_in("\u{feff}; comment\nkey = K\noffset = 0,25 # right\nfrom_kmh=500\nrubbish = 3\nstiffness = much\n");
        assert_eq!(e.key.unwrap().code, 'K' as i32);
        assert_eq!((e.controller.offset, e.controller.from_kmh, e.controller.stiffness), (0.25, 80.0, 1.0));
        assert_eq!(h.len(), 2);
    }

    /// Files from versions up to 0.1.1 have German names in them.
    #[test]
    fn older_files() {
        let old = "taste = Strg+Umschalt+Entf\nlenkradknopf = 4\nknoepfe_melden = 1\ngleich_an = ja\nlautstaerke = 10\nstraffheit = 1.3\n\
                   versatz = 0.2\nkurvenausgleich = 0\nautomatisch_weiter = nein\nbremse_gibt_ab = 0\nblinker_gibt_ab = 0\nuebernahme = 2\nab_kmh = 30\naufzeichnung = 1\n";
        let new = "key = Ctrl+Shift+Delete\nwheel_button = 4\nreport_buttons = 1\non_at_start = yes\nvolume = 10\nstiffness = 1.3\n\
                   offset = 0.2\ncorner_compensation = 0\nauto_resume = no\nbrake_hands_over = 0\nindicator_hands_over = 0\ntakeover = 2\nfrom_kmh = 30\nrecording = 1\n";
        assert_eq!(read_in(old), read_in(new));
        assert!(read_in(old).1.is_empty() && read_in(old).0 != Settings::default());
    }

    #[test]
    fn shipped_file_matches_the_defaults() {
        let (e, h) = read_in(include_str!("../spurassistent.ini"));
        assert_eq!((e, h), (Settings::default(), Vec::new()));
    }
}
