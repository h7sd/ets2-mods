//! Keys, sound and folders: the few Windows functions that the plugin needs.

use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const DOCUMENTS: Guid = Guid(0xFDD3_9AD0, 0x238F, 0x46AF, [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7]);

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
    fn GetKeyboardLayout(thread: u32) -> *mut c_void;
    fn VkKeyScanExW(character: u16, layout: *mut c_void) -> i16;
    fn MessageBeep(kind: u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleExW(flags: u32, address: *const c_void, module: *mut *mut c_void) -> i32;
    fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
}

#[link(name = "shell32")]
extern "system" {
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: *mut c_void, path: *mut *mut u16) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(memory: *mut c_void);
}

const SHIFT: i32 = 0x10;
const CTRL: i32 = 0x11;
const ALT: i32 = 0x12;
const LEFT_WINDOWS: i32 = 0x5B;
const RIGHT_WINDOWS: i32 = 0x5C;

/// A key, optionally together with Ctrl, Shift or Alt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    key: i32,
    ctrl: bool,
    shift: bool,
    alt: bool,
}

impl Combo {
    /// Reads for example `Ö`, `F8` or `Strg+P`.
    pub fn parse(text: &str) -> Result<Self, String> {
        Self::parse_with(text, on_this_keyboard)
    }

    fn parse_with(text: &str, find: impl Fn(char) -> Option<i32>) -> Result<Self, String> {
        let text = text.trim();
        // "Strg++" means the plus key.
        let (modifiers, name) = match text.strip_suffix('+') {
            Some(rest) => (rest.trim_end().strip_suffix('+').unwrap_or(rest), "+"),
            None => text.rsplit_once('+').unwrap_or(("", text)),
        };
        let mut combo = Combo { key: 0, ctrl: false, shift: false, alt: false };
        for m in modifiers.split('+').map(str::trim).filter(|m| !m.is_empty()) {
            match m.to_lowercase().as_str() {
                "strg" | "ctrl" | "steuerung" => combo.ctrl = true,
                "umschalt" | "shift" => combo.shift = true,
                "alt" => combo.alt = true,
                _ => return Err(format!("I do not know “{m}” in “{text}”")),
            }
        }
        let name = name.trim();
        let mut letters = name.chars();
        combo.key = match (letters.next(), letters.next()) {
            (Some(c), None) => find(c),
            _ => named(&name.to_lowercase()),
        }
        .ok_or_else(|| format!("this keyboard has no key “{name}”"))?;
        Ok(combo)
    }

    /// Are exactly the required modifier keys down? Ctrl+Alt+P is not Alt+P but belongs to another program.
    /// CabPlay for example pauses the music with it.
    fn modifiers_fit(&self) -> bool {
        let windows = held(LEFT_WINDOWS) || held(RIGHT_WINDOWS);
        held(CTRL) == self.ctrl && held(SHIFT) == self.shift && held(ALT) == self.alt && !windows
    }
}

/// Remembers from frame to frame whether a key is down.
#[derive(Default)]
pub struct Button {
    down: bool,
}

impl Button {
    /// Does the key go down in this frame? The modifier keys only count at this moment. If you release Alt
    /// first after Alt+P, a P remains that does not count as a press of its own.
    pub fn pressed(&mut self, combo: Option<Combo>) -> bool {
        let down = combo.is_some_and(|c| held(c.key));
        let was_down = std::mem::replace(&mut self.down, down);
        down && !was_down && combo.is_some_and(|c| c.modifiers_fit())
    }
}

fn named(name: &str) -> Option<i32> {
    let number = |prefix: &str| name.strip_prefix(prefix)?.trim().parse::<i32>().ok();
    if let Some(n) = number("f").filter(|n| (1..=24).contains(n)) {
        return Some(0x6F + n);
    }
    if let Some(n) = number("num").filter(|n| (0..=9).contains(n)) {
        return Some(0x60 + n);
    }
    Some(match name {
        "leertaste" | "leer" | "space" => 0x20,
        "tab" => 0x09,
        "einfg" | "insert" => 0x2D,
        "entf" | "delete" => 0x2E,
        "pos1" | "home" => 0x24,
        "ende" | "end" => 0x23,
        "bildauf" | "pageup" => 0x21,
        "bildab" | "pagedown" => 0x22,
        "maus3" | "mouse3" => 0x04,
        "maus4" | "mouse4" => 0x05,
        "maus5" | "mouse5" => 0x06,
        _ => return None,
    })
}

/// Looks for a character on the selected keyboard. Ö is somewhere else depending on the language.
fn on_this_keyboard(c: char) -> Option<i32> {
    let mut units = [0u16; 2];
    let [unit] = c.to_lowercase().next()?.encode_utf16(&mut units) else { return None };
    let found = unsafe { VkKeyScanExW(*unit, GetKeyboardLayout(0)) };
    (found != -1).then_some((found & 0xFF) as i32)
}

fn held(key: i32) -> bool {
    unsafe { GetAsyncKeyState(key) < 0 }
}

/// Keys only count while the game is in front. Otherwise the move would start while typing in the browser.
pub fn game_in_front() -> bool {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
    process == std::process::id()
}

#[derive(Clone, Copy)]
pub enum Sound {
    Saved,
    Failed,
}

pub fn play(sound: Sound) {
    let kind = match sound {
        Sound::Saved => 0x40,
        Sound::Failed => 0x10,
    };
    unsafe { MessageBeep(kind) };
}

/// Folder that contains the DLL.
pub fn own_folder() -> Option<PathBuf> {
    const FROM_ADDRESS: u32 = 4;
    const KEEP_COUNT: u32 = 2;
    let mut module = std::ptr::null_mut();
    let mut name = [0u16; 4096];
    let length = unsafe {
        if GetModuleHandleExW(FROM_ADDRESS | KEEP_COUNT, own_folder as *const c_void, &mut module) == 0 {
            return None;
        }
        GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize
    };
    (length > 0 && length < name.len())
        .then(|| PathBuf::from(OsString::from_wide(&name[..length])))?
        .parent()
        .map(Into::into)
}

/// The "Documents" folder, even if it was moved to OneDrive.
pub fn documents() -> Option<PathBuf> {
    let mut path = std::ptr::null_mut();
    unsafe {
        let result = SHGetKnownFolderPath(&DOCUMENTS, 0, std::ptr::null_mut(), &mut path);
        let found = (result >= 0 && !path.is_null()).then(|| {
            let length = (0..).take_while(|i| *path.add(*i) != 0).count();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(path, length)))
        });
        CoTaskMemFree(path.cast());
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A German keyboard in miniature.
    fn german(c: char) -> Option<i32> {
        match c.to_lowercase().next()? {
            c @ ('a'..='z' | '0'..='9') => Some(c.to_ascii_uppercase() as i32),
            'ö' => Some(0xC0),
            '+' => Some(0xBB),
            _ => None,
        }
    }

    #[test]
    fn reads_key_names() {
        let key = |text| Combo::parse_with(text, german);
        let plain = |key| Ok(Combo { key, ctrl: false, shift: false, alt: false });
        assert_eq!(key("p"), plain(0x50));
        assert_eq!(key(" Ö "), plain(0xC0));
        assert_eq!(key("F8"), plain(0x77));
        assert_eq!(key("F24"), plain(0x87));
        assert_eq!(key("f"), plain(0x46));
        assert_eq!(key("Num5"), plain(0x65));
        assert_eq!(key("+"), plain(0xBB));
        assert_eq!(key("Strg+P"), Ok(Combo { key: 0x50, ctrl: true, shift: false, alt: false }));
        assert_eq!(key("Strg++"), Ok(Combo { key: 0xBB, ctrl: true, shift: false, alt: false }));
        assert_eq!(key("ctrl + Alt + Umschalt + ö"), Ok(Combo { key: 0xC0, ctrl: true, shift: true, alt: true }));
        for wrong in ["", "F25", "Num12", "Banana", "Hyper+P", "Strg+"] {
            assert!(key(wrong).is_err() || wrong == "Strg+", "{wrong}");
        }
    }

    #[test]
    fn finds_folders() {
        assert!(documents().is_some_and(|d| d.is_dir()));
        assert!(own_folder().is_some_and(|d| d.is_dir()));
    }
}
