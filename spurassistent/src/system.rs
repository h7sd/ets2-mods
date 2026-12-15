//! Was direkt mit Windows spricht: Tasten, Lenkradknöpfe, Töne, Ordner.

use crate::einstellungen::Taste;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Default)]
struct JoyInfo {
    groesse: u32,
    merker: u32,
    achsen: [u32; 6],
    knoepfe: u32,
    _rest: [u32; 4],
}

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(taste: i32) -> i16;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(fenster: *mut c_void, prozess: *mut u32) -> u32;
}

#[link(name = "winmm")]
extern "system" {
    fn joyGetPosEx(geraet: u32, info: *mut JoyInfo) -> u32;
    fn PlaySoundA(daten: *const u8, modul: *mut c_void, merker: u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleExW(merker: u32, adresse: *const c_void, modul: *mut *mut c_void) -> i32;
    fn GetModuleFileNameW(modul: *mut c_void, puffer: *mut u16, laenge: u32) -> u32;
}

fn modulpfad(modul: *mut c_void) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut puffer = vec![0u16; 4096];
    let n = unsafe { GetModuleFileNameW(modul, puffer.as_mut_ptr(), puffer.len() as u32) } as usize;
    (n > 0 && n < puffer.len()).then(|| std::ffi::OsString::from_wide(&puffer[..n]).into())
}

/// Ordner, in dem diese DLL liegt
pub fn eigener_ordner() -> Option<PathBuf> {
    const AUS_ADRESSE: u32 = 4;
    const NICHT_ZAEHLEN: u32 = 2;
    let mut modul = std::ptr::null_mut();
    let adresse = eigener_ordner as fn() -> Option<PathBuf> as *const c_void;
    let gut = unsafe { GetModuleHandleExW(AUS_ADRESSE | NICHT_ZAEHLEN, adresse, &mut modul) } != 0;
    Some(modulpfad(if gut { modul } else { return None })?.parent()?.to_path_buf())
}

/// Hauptordner des Spiels, aus dem Pfad des laufenden Programms (...\bin\win_x64\eurotrucks2.exe)
pub fn spielordner() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SPURASSISTENT_SPIELORDNER") {
        return Some(p.into()); // nur für den Probelauf außerhalb des Spiels
    }
    Some(modulpfad(std::ptr::null_mut())?.ancestors().nth(3)?.to_path_buf())
}

fn gehalten(code: i32) -> bool {
    unsafe { GetAsyncKeyState(code) < 0 }
}

/// Genau die verlangten Zusatztasten sind unten. Die Windows-Taste gehört nie dazu.
fn zusatztasten_passen(t: &Taste) -> bool {
    const UMSCHALT: i32 = 0x10;
    const STRG: i32 = 0x11;
    const ALT: i32 = 0x12;
    const WINDOWS: [i32; 2] = [0x5B, 0x5C];
    gehalten(STRG) == t.strg
        && gehalten(ALT) == t.alt
        && gehalten(UMSCHALT) == t.umschalt
        && !WINDOWS.into_iter().any(gehalten)
}

/// Erkennt, wann die Taste neu gedrückt wird
pub struct Tastendruck {
    unten: bool,
    zuletzt: Instant,
}

impl Tastendruck {
    pub fn neu() -> Self {
        // Eine Taste, die beim Start schon unten ist, gilt nicht als Druck
        Tastendruck { unten: true, zuletzt: Instant::now() }
    }

    /// Geht die Taste in diesem Bild herunter? Zusatztasten und Vordergrund zählen nur in diesem Moment.
    /// Wer bei Strg+F8 zuerst Strg loslässt, hält danach F8 allein. Das ist kein eigener Druck.
    pub fn frisch(&mut self, t: &Taste) -> bool {
        let unten = gehalten(t.code);
        // Ruft das Spiel das Plugin im Hintergrund nicht auf, ist unbekannt, wann die Taste heruntergegangen ist
        let luecke = self.zuletzt.elapsed() > Duration::from_millis(500);
        self.zuletzt = Instant::now();
        let vorher = std::mem::replace(&mut self.unten, unten) || luecke;
        unten && !vorher && zusatztasten_passen(t) && im_vordergrund()
    }
}
fn im_vordergrund() -> bool {
    let mut prozess = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut prozess) };
    prozess == std::process::id()
}

/// Fragt die Lenkradknöpfe in einem eigenen Faden ab, weil das bei fehlenden Geräten stocken kann
pub struct Lenkradknoepfe {
    halt: Arc<AtomicBool>,
    /// Zähler: so oft wurde der eingestellte Knopf gedrückt
    pub druecke: Arc<AtomicU32>,
    /// Zuletzt gedrückter Knopf, 0 wenn keiner
    pub letzter: Arc<AtomicU32>,
    faden: Option<JoinHandle<()>>,
}

impl Lenkradknoepfe {
    pub fn beobachten(knopf: u32) -> Self {
        let (halt, druecke, letzter) =
            (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        let (h, d, l) = (halt.clone(), druecke.clone(), letzter.clone());
        let faden = std::thread::spawn(move || {
            const NUR_KNOEPFE: u32 = 0x80;
            let lesen = |geraet: u32| {
                let mut info = JoyInfo { groesse: 52, merker: NUR_KNOEPFE, ..Default::default() };
                (unsafe { joyGetPosEx(geraet, &mut info) } == 0).then_some(info.knoepfe)
            };
            let mut geraete: Vec<(u32, u32)> = Vec::new();
            let mut runde = 0u32;
            while !h.load(Relaxed) {
                if runde % 250 == 0 {
                    // alle fünf Sekunden nach neu angesteckten Geräten sehen
                    for g in 0..16 {
                        if !geraete.iter().any(|x| x.0 == g) {
                            geraete.extend(lesen(g).map(|k| (g, k)));
                        }
                    }
                }
                runde = runde.wrapping_add(1);
                geraete.retain_mut(|(g, alt)| {
                    let Some(neu) = lesen(*g) else { return false };
                    let frisch = neu & !*alt;
                    *alt = neu;
                    if frisch != 0 && im_vordergrund() {
                        l.store(frisch.trailing_zeros() + 1, Relaxed);
                        if knopf > 0 && frisch >> (knopf - 1) & 1 == 1 {
                            d.fetch_add(1, Relaxed);
                        }
                    }
                    true
                });
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        Lenkradknoepfe { halt, druecke, letzter, faden: Some(faden) }
    }
}

impl Drop for Lenkradknoepfe {
    fn drop(&mut self) {
        // Der Faden muss enden, bevor das Spiel die DLL entlädt
        self.halt.store(true, Relaxed);
        if let Some(f) = self.faden.take() {
            let _ = f.join();
        }
    }
}

// ---------- Töne ----------

#[derive(Clone, Copy)]
pub enum Ton {
    An,
    Aus,
    Abgabe,
    Vorwarnung,
}

const RATE: u32 = 22050;

/// Kleine WAV-Datei im Speicher: Töne als (Frequenz, Dauer in ms), Frequenz 0 ist Stille
fn wav(toene: &[(f32, u32)], lautstaerke: u32) -> Vec<u8> {
    let mut daten: Vec<u8> = Vec::new();
    for &(hz, ms) in toene {
        let n = RATE * ms / 1000;
        for i in 0..n {
            // weich an- und ausklingen, sonst knackt es
            let rand = (i.min(n - 1 - i) as f32 / (RATE as f32 * 0.008)).min(1.0);
            let w = (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin();
            let x = w * rand * lautstaerke.min(100) as f32 / 100.0 * 0.6 * i16::MAX as f32;
            daten.extend((x as i16).to_le_bytes());
        }
    }
    let mut aus = Vec::with_capacity(44 + daten.len());
    aus.extend(b"RIFF");
    aus.extend((36 + daten.len() as u32).to_le_bytes());
    aus.extend(b"WAVEfmt ");
    aus.extend(16u32.to_le_bytes());
    aus.extend(1u16.to_le_bytes()); // unkomprimiert
    aus.extend(1u16.to_le_bytes()); // ein Kanal
    aus.extend(RATE.to_le_bytes());
    aus.extend((RATE * 2).to_le_bytes());
    aus.extend(2u16.to_le_bytes());
    aus.extend(16u16.to_le_bytes());
    aus.extend(b"data");
    aus.extend((daten.len() as u32).to_le_bytes());
    aus.extend(daten);
    aus
}

pub fn spielen(ton: Ton, lautstaerke: u32) {
    // Windows liest die Daten noch, während der Ton läuft. Sie bleiben deshalb bis zum Programmende liegen.
    static TOENE: OnceLock<[Vec<u8>; 4]> = OnceLock::new();
    if lautstaerke == 0 {
        return;
    }
    let toene = TOENE.get_or_init(|| {
        [
            wav(&[(660.0, 90), (990.0, 130)], lautstaerke),
            wav(&[(660.0, 90), (440.0, 130)], lautstaerke),
            wav(&[(880.0, 110), (0.0, 60), (880.0, 110), (0.0, 60), (880.0, 160)], lautstaerke),
            wav(&[(740.0, 120)], lautstaerke),
        ]
    });
    const NEBENHER: u32 = 1;
    const KEIN_ERSATZTON: u32 = 2;
    const AUS_SPEICHER: u32 = 4;
    unsafe {
        PlaySoundA(toene[ton as usize].as_ptr(), std::ptr::null_mut(), NEBENHER | KEIN_ERSATZTON | AUS_SPEICHER);
    }
}

pub fn stille() {
    unsafe { PlaySoundA(std::ptr::null(), std::ptr::null_mut(), 0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_kopf() {
        let w = wav(&[(440.0, 100)], 50);
        assert_eq!(w.len(), 44 + 2205 * 2);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()), 4410);
    }

    #[test]
    fn joyinfo_groesse() {
        assert_eq!(std::mem::size_of::<JoyInfo>(), 52);
    }
}
