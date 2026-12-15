//! What talks to Windows directly: keys, steering wheel buttons, sounds, folders.

use crate::settings::Key;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Default)]
struct JoyInfo {
    size: u32,
    flags: u32,
    axles: [u32; 6],
    buttons: u32,
    _rest: [u32; 4],
}

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(window: *mut c_void, process_id: *mut u32) -> u32;
}

#[link(name = "winmm")]
extern "system" {
    fn joyGetPosEx(device: u32, info: *mut JoyInfo) -> u32;
    fn PlaySoundA(data: *const u8, module: *mut c_void, flags: u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleExW(flags: u32, address: *const c_void, module: *mut *mut c_void) -> i32;
    fn GetModuleFileNameW(module: *mut c_void, buffer: *mut u16, length: u32) -> u32;
}

fn module_file(module: *mut c_void) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut buffer = vec![0u16; 4096];
    let n = unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    (n > 0 && n < buffer.len()).then(|| std::ffi::OsString::from_wide(&buffer[..n]).into())
}

/// Folder that contains this DLL
pub fn own_folder() -> Option<PathBuf> {
    const FROM_ADDRESS: u32 = 4;
    const DO_NOT_COUNT: u32 = 2;
    let mut module = std::ptr::null_mut();
    let address = own_folder as fn() -> Option<PathBuf> as *const c_void;
    let good = unsafe { GetModuleHandleExW(FROM_ADDRESS | DO_NOT_COUNT, address, &mut module) } != 0;
    Some(module_file(if good { module } else { return None })?.parent()?.to_path_buf())
}

/// Main folder of the game, from the path of the running program (...\bin\win_x64\eurotrucks2.exe)
pub fn game_folder() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SPURASSISTENT_GAME_FOLDER") {
        return Some(p.into()); // only for the test run outside the game
    }
    Some(module_file(std::ptr::null_mut())?.ancestors().nth(3)?.to_path_buf())
}

fn held(code: i32) -> bool {
    unsafe { GetAsyncKeyState(code) < 0 }
}

/// Exactly the required modifier keys are down. The Windows key is never one of them.
fn modifiers_fit(t: &Key) -> bool {
    const SHIFT: i32 = 0x10;
    const CTRL: i32 = 0x11;
    const ALT: i32 = 0x12;
    const WINDOWS: [i32; 2] = [0x5B, 0x5C];
    held(CTRL) == t.ctrl
        && held(ALT) == t.alt
        && held(SHIFT) == t.shift
        && !WINDOWS.into_iter().any(held)
}

/// Detects when the key is newly pressed
pub struct KeyPress {
    down: bool,
    lately: Instant,
}

impl KeyPress {
    pub fn new() -> Self {
        // A key that is already down at the start does not count as a press
        KeyPress { down: true, lately: Instant::now() }
    }

    /// Does the key go down in this frame? Modifier keys and being in front only count at this moment. If
    /// you release Ctrl first after Ctrl+F8, you then hold F8 alone. That is not a press of its own.
    pub fn fresh(&mut self, t: &Key) -> bool {
        let down = held(t.code);
        // If the game does not call the plugin in the background, it is unknown when the key went down
        let gap = self.lately.elapsed() > Duration::from_millis(500);
        self.lately = Instant::now();
        let previous = std::mem::replace(&mut self.down, down) || gap;
        down && !previous && modifiers_fit(t) && in_foreground()
    }
}
fn in_foreground() -> bool {
    let mut process_id = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process_id) };
    process_id == std::process::id()
}

/// Asks for the steering wheel buttons in a thread of its own, because that can stall if devices are
/// missing
pub struct WheelButtons {
    stop: Arc<AtomicBool>,
    /// Counter: this is how often the configured button was pressed
    pub presses: Arc<AtomicU32>,
    /// Button pressed last, 0 if none
    pub latest: Arc<AtomicU32>,
    worker: Option<JoinHandle<()>>,
}

impl WheelButtons {
    pub fn observe(button: u32) -> Self {
        let (stop, presses, latest) =
            (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        let (h, d, l) = (stop.clone(), presses.clone(), latest.clone());
        let worker = std::thread::spawn(move || {
            const BUTTONS_ONLY: u32 = 0x80;
            let read_in = |device: u32| {
                let mut info = JoyInfo { size: 52, flags: BUTTONS_ONLY, ..Default::default() };
                (unsafe { joyGetPosEx(device, &mut info) } == 0).then_some(info.buttons)
            };
            let mut devices: Vec<(u32, u32)> = Vec::new();
            let mut round_no = 0u32;
            while !h.load(Relaxed) {
                if round_no % 250 == 0 {
                    // look for newly connected devices every five seconds
                    for g in 0..16 {
                        if !devices.iter().any(|x| x.0 == g) {
                            devices.extend(read_in(g).map(|k| (g, k)));
                        }
                    }
                }
                round_no = round_no.wrapping_add(1);
                devices.retain_mut(|(g, old)| {
                    let Some(new) = read_in(*g) else { return false };
                    let fresh = new & !*old;
                    *old = new;
                    if fresh != 0 && in_foreground() {
                        l.store(fresh.trailing_zeros() + 1, Relaxed);
                        if button > 0 && fresh >> (button - 1) & 1 == 1 {
                            d.fetch_add(1, Relaxed);
                        }
                    }
                    true
                });
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        WheelButtons { stop, presses, latest, worker: Some(worker) }
    }
}

impl Drop for WheelButtons {
    fn drop(&mut self) {
        // The thread has to end before the game unloads the DLL
        self.stop.store(true, Relaxed);
        if let Some(f) = self.worker.take() {
            let _ = f.join();
        }
    }
}

// ---------- Tones ----------

#[derive(Clone, Copy)]
pub enum Tone {
    On,
    Off,
    HandOver,
    EarlyWarning,
}

const RATE: u32 = 22050;

/// Small WAV file in memory: tones as (frequency, duration in ms), frequency 0 is silence
fn wav(tones: &[(f32, u32)], volume: u32) -> Vec<u8> {
    let mut data: Vec<u8> = Vec::new();
    for &(hz, ms) in tones {
        let n = RATE * ms / 1000;
        for i in 0..n {
            // fade in and out softly, otherwise it clicks
            let edge = (i.min(n - 1 - i) as f32 / (RATE as f32 * 0.008)).min(1.0);
            let w = (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin();
            let x = w * edge * volume.min(100) as f32 / 100.0 * 0.6 * i16::MAX as f32;
            data.extend((x as i16).to_le_bytes());
        }
    }
    let mut out = Vec::with_capacity(44 + data.len());
    out.extend(b"RIFF");
    out.extend((36 + data.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // uncompressed
    out.extend(1u16.to_le_bytes()); // one channel
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out
}

pub fn play(tone: Tone, volume: u32) {
    // Windows still reads the data while the tone is playing. That is why it stays until the program ends.
    static TONES: OnceLock<[Vec<u8>; 4]> = OnceLock::new();
    if volume == 0 {
        return;
    }
    let tones = TONES.get_or_init(|| {
        [
            wav(&[(660.0, 90), (990.0, 130)], volume),
            wav(&[(660.0, 90), (440.0, 130)], volume),
            wav(&[(880.0, 110), (0.0, 60), (880.0, 110), (0.0, 60), (880.0, 160)], volume),
            wav(&[(740.0, 120)], volume),
        ]
    });
    const IN_BACKGROUND: u32 = 1;
    const NO_DEFAULT_SOUND: u32 = 2;
    const FROM_MEMORY: u32 = 4;
    unsafe {
        PlaySoundA(tones[tone as usize].as_ptr(), std::ptr::null_mut(), IN_BACKGROUND | NO_DEFAULT_SOUND | FROM_MEMORY);
    }
}

pub fn stille() {
    unsafe { PlaySoundA(std::ptr::null(), std::ptr::null_mut(), 0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header() {
        let w = wav(&[(440.0, 100)], 50);
        assert_eq!(w.len(), 44 + 2205 * 2);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()), 4410);
    }

    #[test]
    fn joyinfo_size() {
        assert_eq!(std::mem::size_of::<JoyInfo>(), 52);
    }
}
