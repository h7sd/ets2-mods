//! Test drive without the game: loads the finished DLL and behaves towards it like ETS2.
//!
//! Usage: `cargo run --release --example test_drive -- <navi_blick.dll> <empty folder>`
//!
//! The camera and the way inputs are passed on are rebuilt the way version 1.62.3.3 calculates them. Key
//! presses, the window query and sound are redirected for this DLL only: nothing is sent to Windows and
//! nothing outside the given folder is changed.

use navi_blick::sdk::{self, *};
use std::ffi::{c_char, c_void, CStr, CString};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::Duration;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut u8;
    fn FreeLibrary(module: *mut u8) -> i32;
    fn GetProcAddress(module: *mut u8, name: *const c_char) -> *mut c_void;
    fn VirtualProtect(address: *mut c_void, size: usize, protection: u32, old: *mut u32) -> i32;
}

// --- Fake Windows functions -----------------------------------------------------------------

static KEYS: Mutex<Vec<i32>> = Mutex::new(vec![]);
static IN_FRONT: AtomicBool = AtomicBool::new(true);
static BEEPS: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn fake_key(key: i32) -> i16 {
    if KEYS.lock().unwrap().contains(&key) { i16::MIN } else { 0 }
}
unsafe extern "system" fn fake_process(_: *mut c_void, process: *mut u32) -> u32 {
    *process = if IN_FRONT.load(Relaxed) { std::process::id() } else { 4 };
    1
}
unsafe extern "system" fn fake_beep(_: u32) -> i32 {
    BEEPS.fetch_add(1, Relaxed);
    1
}

/// Replaces a function that the DLL gets from Windows, only in the DLL's own table.
unsafe fn redirect(module: *mut u8, function: &str, to: *const c_void) {
    let u32_at = |offset: usize| module.add(offset).cast::<u32>().read_unaligned() as usize;
    let pe = u32_at(0x3C);
    let mut import = u32_at(pe + 24 + 112 + 8);
    while u32_at(import + 12) != 0 {
        let (names, slots) = (u32_at(import), u32_at(import + 16));
        for i in 0.. {
            let name = module.add(names + i * 8).cast::<u64>().read_unaligned();
            if name == 0 {
                break;
            }
            let by_name = name >> 63 == 0;
            if by_name && CStr::from_ptr(module.add(name as usize + 2).cast()).to_str() == Ok(function) {
                let slot = module.add(slots + i * 8).cast::<*const c_void>();
                let mut old = 0;
                assert!(VirtualProtect(slot.cast(), 8, 4, &mut old) != 0);
                slot.write(to);
                VirtualProtect(slot.cast(), 8, old, &mut old);
                return;
            }
        }
        import += 20;
    }
    panic!("the DLL does not use {function}");
}

// --- The game's side ------------------------------------------------------------------------

struct Device {
    event: InputEventFn,
    names: Vec<String>,
    kinds: Vec<u32>,
}

static EVENTS: Mutex<[Option<EventFn>; 8]> = Mutex::new([None; 8]);
static CHANNEL: Mutex<Option<ChannelFn>> = Mutex::new(None);
static DEVICE: Mutex<Option<Device>> = Mutex::new(None);
static LINES: Mutex<Vec<String>> = Mutex::new(vec![]);

unsafe extern "system" fn game_log(_: i32, text: *const c_char) {
    let text = CStr::from_ptr(text).to_str().expect("the log has to be UTF-8").to_string();
    println!("      game log: {text}");
    LINES.lock().unwrap().push(text);
}
unsafe extern "system" fn register_event(event: u32, callback: EventFn, _: Context) -> i32 {
    EVENTS.lock().unwrap()[event as usize] = Some(callback);
    OK
}
unsafe extern "system" fn unregister_event(_: u32) -> i32 {
    OK
}
unsafe extern "system" fn register_channel(
    name: *const c_char, index: u32, kind: u32, flags: u32, callback: ChannelFn, _: Context,
) -> i32 {
    assert_eq!(CStr::from_ptr(name), c"truck.head.offset");
    assert_eq!((index, kind, flags), (NIL, TYPE_FPLACEMENT, 3));
    *CHANNEL.lock().unwrap() = Some(callback);
    OK
}
unsafe extern "system" fn unregister_channel(_: *const c_char, _: u32, _: u32) -> i32 {
    OK
}
unsafe extern "system" fn register_device(device: *const InputDevice) -> i32 {
    let d = &*device;
    let allowed = |text: &str, extra: &str| {
        !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    let name = CStr::from_ptr(d.name).to_str().unwrap();
    assert!(allowed(name, "_") && name == name.to_lowercase());
    assert!(allowed(CStr::from_ptr(d.display_name).to_str().unwrap(), "_ ."));
    assert_eq!(d.kind, DEVICE_SEMANTICAL);
    let inputs = std::slice::from_raw_parts(d.inputs, d.input_count as usize);
    for i in inputs {
        assert!(allowed(CStr::from_ptr(i.display_name).to_str().unwrap(), "_ ."));
    }
    *DEVICE.lock().unwrap() = Some(Device {
        event: d.event,
        names: inputs.iter().map(|i| CStr::from_ptr(i.name).to_str().unwrap().into()).collect(),
        kinds: inputs.iter().map(|i| i.value_type).collect(),
    });
    OK
}

/// Order in which the game works through a frame. I do not know which one it really is, so the plugin has
/// to cope with all of them.
#[derive(Clone, Copy, Debug)]
enum Order {
    InputCameraTelemetry,
    TelemetryInputCamera,
    InputTelemetryCamera,
}

struct Game {
    order: Order,
    fps: f64,
    clock: u64,
    yaw: f64,
    pitch: f64,
    zoom: f64,
    inside: bool,
    /// Last state of every input. It stays until the plugin sends something new.
    values: [f32; 4],
    activated: bool,
    /// Sum of all rotations, including those that arrive in the outside view.
    sum: [f64; 2],
    turned: u32,
}

impl Game {
    unsafe fn poll_input(&mut self) {
        let device = DEVICE.lock().unwrap();
        let d = device.as_ref().unwrap();
        // After every change the game asks from the start again, with the flag "first in frame".
        for _ in 0..100 {
            let mut flags = if std::mem::replace(&mut self.activated, true) { 1 } else { 3 };
            let changed = loop {
                let mut event = InputEvent::EMPTY;
                event.index = 77;
                match (d.event)(&mut event, flags, null_mut()) {
                    NOT_FOUND => return,
                    OK => {}
                    e => panic!("the game would disconnect the plugin now: {e}"),
                }
                flags = 0;
                let i = event.index as usize;
                let value = if d.kinds[i] == TYPE_BOOL { (event.data.flag != 0) as u8 as f32 } else { event.data.float };
                assert!(value.is_finite());
                if self.values[i] != value {
                    self.values[i] = value;
                    break true;
                }
            };
            assert!(changed);
        }
        panic!("the plugin does not stop sending inputs");
    }

    fn camera(&mut self) {
        let [rotate, left_right, up_down, zoom] = self.values;
        if rotate != 0.0 {
            let turn = [-left_right as f64 * 0.3, -up_down as f64 * 0.3];
            self.sum = [self.sum[0] + turn[0], self.sum[1] + turn[1]];
            self.turned += 1;
            if self.inside {
                self.yaw = (self.yaw + turn[0]).clamp(-137.0, 172.0);
                self.pitch = (self.pitch + turn[1]).clamp(-45.0, 53.0);
            }
        }
        let goal = if zoom != 0.0 { 0.5 } else { 1.0 };
        let most = 2.5 / self.fps;
        self.zoom += (goal - self.zoom).clamp(-most, most);
    }

    unsafe fn telemetry(&mut self) {
        self.clock += (1e6 / self.fps) as u64;
        let start = FrameStart {
            flags: 0, _padding: 0, render_time: self.clock, simulation_time: self.clock, paused_simulation_time: self.clock,
        };
        call(EVENT_FRAME_START, (&start as *const FrameStart).cast());
        let placement = Placement {
            position: [0.0; 3],
            heading: (self.yaw / 360.0).rem_euclid(1.0) as f32,
            pitch: (self.pitch / 360.0) as f32,
            roll: 0.0,
        };
        let value = Value { kind: TYPE_FPLACEMENT, _padding: 0, data: ValueData { placement } };
        let callback = CHANNEL.lock().unwrap().unwrap();
        callback(c"truck.head.offset".as_ptr(), NIL, &value, null_mut());
        call(EVENT_FRAME_END, null_mut());
    }

    fn frame(&mut self) {
        unsafe {
            match self.order {
                Order::InputCameraTelemetry => {
                    self.poll_input();
                    self.camera();
                    self.telemetry();
                }
                Order::TelemetryInputCamera => {
                    self.telemetry();
                    self.poll_input();
                    self.camera();
                }
                Order::InputTelemetryCamera => {
                    self.poll_input();
                    self.telemetry();
                    self.camera();
                }
            }
        }
    }

    fn seconds(&mut self, seconds: f64) {
        for _ in 0..(seconds * self.fps).ceil() as u32 {
            self.frame();
        }
    }

    /// Presses a key combination for 80 milliseconds.
    fn press(&mut self, keys: &[i32]) {
        self.hold(keys);
        KEYS.lock().unwrap().clear();
        self.seconds(0.02);
    }

    /// From now on exactly these keys are down.
    fn hold(&mut self, keys: &[i32]) {
        *KEYS.lock().unwrap() = keys.to_vec();
        self.seconds(0.08);
    }

    fn look(&mut self, yaw: f64, pitch: f64) {
        (self.yaw, self.pitch) = (yaw, pitch);
        self.seconds(0.05);
    }

    #[track_caller]
    fn expect(&self, yaw: f64, pitch: f64, zoomed: bool, what: &str) {
        let off = (self.yaw - yaw).hypot(self.pitch - pitch);
        assert!(off < 0.3, "{what}: {:.2}/{:.2} instead of {yaw}/{pitch}", self.yaw, self.pitch);
        assert_eq!(self.zoom, if zoomed { 0.5 } else { 1.0 }, "{what}: zoom");
        assert_eq!(self.values[..3], [0.0; 3], "{what}: the mouse has to be free");
    }
}

unsafe fn call(event: u32, info: *const c_void) {
    let callback = EVENTS.lock().unwrap()[event as usize];
    callback.unwrap_or_else(|| panic!("event {event} is not registered"))(event, info, null_mut());
}

fn send_truck(id: &str) {
    let id = CString::new(id).unwrap();
    let text = |name: &'static CStr, value: *const c_char| NamedValue {
        name: name.as_ptr(), index: NIL, _padding: 0,
        value: Value { kind: TYPE_STRING, _padding: 0, data: ValueData { string: value } },
    };
    let mut end = text(c"", null_mut());
    end.name = null_mut();
    let attributes = [text(c"brand_id", c"any".as_ptr()), text(c"id", id.as_ptr()), end];
    for (name, list) in [(c"job", &attributes[2..]), (c"truck", &attributes[..])] {
        let info = Configuration { id: name.as_ptr(), attributes: list.as_ptr() };
        unsafe { call(EVENT_CONFIGURATION, (&info as *const Configuration).cast()) };
    }
}

struct Plugin {
    module: *mut u8,
}

impl Plugin {
    unsafe fn function<T: Copy>(&self, name: &CStr) -> T {
        let f = GetProcAddress(self.module, name.as_ptr());
        assert!(!f.is_null(), "{name:?} is missing in the DLL");
        std::mem::transmute_copy(&f)
    }

    fn load(dll: &Path) -> Self {
        unsafe {
            let name: Vec<u16> = dll.as_os_str().encode_wide().chain([0]).collect();
            let module = LoadLibraryW(name.as_ptr());
            assert!(!module.is_null(), "Windows does not load the DLL: {}", std::io::Error::last_os_error());
            redirect(module, "GetAsyncKeyState", fake_key as *const c_void);
            redirect(module, "GetWindowThreadProcessId", fake_process as *const c_void);
            redirect(module, "MessageBeep", fake_beep as *const c_void);
            Plugin { module }
        }
    }

    fn init(&self, game_id: &CStr) -> (i32, i32) {
        let common = || CommonParams {
            game_name: c"Euro Truck Simulator 2".as_ptr(), game_id: game_id.as_ptr(),
            game_version: 0x1_0013, _padding: 0, log: game_log,
        };
        let telemetry = TelemetryParams {
            common: common(),
            register_for_event: register_event, unregister_from_event: unregister_event,
            register_for_channel: register_channel, unregister_from_channel: unregister_channel,
        };
        let input = InputParams { common: common(), register_device };
        unsafe {
            let telemetry_init: unsafe extern "system" fn(u32, *const TelemetryParams) -> i32 = self.function(c"scs_telemetry_init");
            let input_init: unsafe extern "system" fn(u32, *const InputParams) -> i32 = self.function(c"scs_input_init");
            // The game starts with the newest version and then goes back.
            assert_eq!(telemetry_init(0x1_0002, &telemetry), UNSUPPORTED);
            assert_eq!(input_init(0x1_0001, &input), UNSUPPORTED);
            assert_eq!(telemetry_init(TELEMETRY_1_01, std::ptr::null()), INVALID_PARAMETER);
            (telemetry_init(TELEMETRY_1_01, &telemetry), input_init(INPUT_1_00, &input))
        }
    }

    fn shutdown(&self) {
        unsafe {
            self.function::<unsafe extern "system" fn()>(c"scs_input_shutdown")();
            self.function::<unsafe extern "system" fn()>(c"scs_telemetry_shutdown")();
        }
    }
}

fn logged(text: &str) -> bool {
    LINES.lock().unwrap().iter().any(|l| l.contains(text))
}

const P: i32 = 0x50;
const SHIFT: i32 = 0x10;
const CTRL: i32 = 0x11;
const ALT: i32 = 0x12;
const WINDOWS: i32 = 0x5B;

fn drive(plugin: &Plugin, ini: &Path, order: Order, fps: f64) {
    println!("\n== {order:?}, {fps} frames per second");
    std::fs::write(ini, navi_blick::config::DEFAULT_TEXT).unwrap();
    LINES.lock().unwrap().clear();
    BEEPS.store(0, Relaxed);
    assert_eq!(plugin.init(c"eut2"), (OK, OK));
    assert_eq!(DEVICE.lock().unwrap().as_ref().unwrap().names, ["camrotate", "camlr", "camud", "camzoom"]);
    let mut g = Game {
        order, fps, clock: 5_000_000, yaw: 3.0, pitch: -8.0, zoom: 1.0, inside: true,
        values: [0.0; 4], activated: false, sum: [0.0; 2], turned: 0,
    };
    send_truck("vehicle.scania.s_2016");

    g.press(&[P]);
    g.seconds(1.0);
    assert_eq!(g.turned, 0, "nothing may happen in the menu");
    unsafe { call(EVENT_STARTED, null_mut()) };
    g.seconds(0.2);

    // There and back without a saved view.
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(-33.0, -20.0, true, "to the usual place");
    assert!(logged("No view saved for"));
    let before = g.turned;
    g.seconds(1.0);
    assert_eq!(g.turned, before, "the camera stays calm at the display");

    // Adjust with the mouse and save.
    g.look(-28.4, -15.2);
    g.press(&[ALT, P]);
    g.expect(-28.4, -15.2, true, "after saving");
    assert!(std::fs::read_to_string(ini).unwrap().contains("[scania.s_2016]\r\nside = -28.40\r\nheight = -15.20"));
    assert_eq!(BEEPS.load(Relaxed), 1);
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(3.0, -8.0, false, "back to the road");
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(-28.4, -15.2, true, "to the own view");
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(3.0, -8.0, false, "back again");

    // Turn round in the middle of the move.
    g.press(&[P]);
    g.seconds(0.2);
    assert!(g.values[0] != 0.0);
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(3.0, -8.0, false, "turned round");

    // Pause in the middle of the move: still at once, after that it continues.
    g.press(&[P]);
    g.seconds(0.2);
    unsafe { call(EVENT_PAUSED, null_mut()) };
    g.seconds(0.1);
    let before = g.turned;
    g.seconds(1.0);
    assert_eq!(g.turned, before, "pause");
    unsafe { call(EVENT_STARTED, null_mut()) };
    g.seconds(1.8);
    g.expect(-28.4, -15.2, true, "arrived after the pause");
    g.press(&[P]);
    g.seconds(1.8);

    // If no more frames arrive, the last value must not keep turning.
    g.press(&[P]);
    g.seconds(0.2);
    std::thread::sleep(Duration::from_millis(350));
    unsafe { g.poll_input() };
    assert_eq!(g.values, [0.0; 4], "hang");
    g.seconds(1.8);
    g.expect(-28.4, -15.2, true, "arrived after the hang");
    g.press(&[P]);
    g.seconds(1.8);

    // Outside view: the plugin notices it and takes the rotation back.
    g.inside = false;
    g.sum = [0.0; 2];
    g.press(&[P]);
    g.seconds(1.8);
    assert!(g.sum[0].abs() < 0.05 && g.sum[1].abs() < 0.05, "outside camera turned by {:?}", g.sum);
    g.expect(3.0, -8.0, false, "outside view");
    assert!(logged("only works in the interior view"));
    g.inside = true;

    // Another truck has its own view.
    send_truck("vehicle.volvo.fh_2024");
    g.look(-40.0, -25.0);
    g.press(&[ALT, P]);
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(0.0, -7.0, false, "straight ahead after saving");
    send_truck("vehicle.scania.s_2016");
    g.seconds(0.1);
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(-28.4, -15.2, true, "the first truck keeps its view");
    g.press(&[P]);
    g.seconds(1.8);

    // With other modifier keys the P belongs to another program. CabPlay pauses with Ctrl+Alt+P.
    let (before, beeps, saved) = (g.turned, BEEPS.load(Relaxed), std::fs::read(ini).unwrap());
    for others in [&[CTRL, ALT][..], &[CTRL], &[SHIFT], &[SHIFT, ALT], &[WINDOWS]] {
        g.press(&[others, &[P]].concat());
        // The modifier keys go up first, the P stays down for a moment.
        g.hold(others);
        g.hold(&[others, &[P]].concat());
        g.hold(&[P]);
        g.press(&[]);
        g.seconds(0.3);
        assert_eq!(g.turned, before, "{others:?} and P moves the camera");
        assert_eq!(BEEPS.load(Relaxed), beeps, "{others:?} and P saves");
    }
    assert!(std::fs::read(ini).unwrap() == saved, "the saved view has to stay");

    // After Alt+P the remaining P must not start a move either.
    g.press(&[P]);
    g.seconds(1.8);
    g.hold(&[ALT]);
    g.hold(&[ALT, P]);
    g.hold(&[P]);
    g.press(&[]);
    g.seconds(0.3);
    assert_eq!(BEEPS.load(Relaxed), beeps + 1, "Alt+P saves");
    g.expect(-28.4, -15.2, true, "Alt released first");
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(0.0, -7.0, false, "then back to the road");

    // Another window is in front.
    IN_FRONT.store(false, Relaxed);
    let before = g.turned;
    g.press(&[P]);
    g.seconds(0.5);
    assert_eq!(g.turned, before, "typing in other programs");
    g.hold(&[P]);
    IN_FRONT.store(true, Relaxed);
    g.hold(&[P]);
    g.press(&[]);
    g.seconds(0.3);
    assert_eq!(g.turned, before, "the P still came from the other program");

    // Another key, set while the game is running.
    let text = std::fs::read_to_string(ini).unwrap().replace("key = P", "key = F8").replace("zoom = yes", "zoom = no");
    std::fs::write(ini, text).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    g.seconds(0.1);
    g.press(&[P]);
    g.seconds(0.5);
    assert_eq!(g.turned, before, "the old key no longer applies");
    g.press(&[0x77]);
    g.seconds(1.8);
    g.expect(-28.4, -15.2, false, "new key, without zoom");
    plugin.shutdown();
}

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    let [source, folder] = &args[..] else { panic!("usage: test_drive <navi_blick.dll> <empty folder>") };
    std::fs::create_dir_all(folder).unwrap();
    let folder = std::path::absolute(folder).unwrap();
    let (dll, ini) = (folder.join("navi_blick.dll"), folder.join(navi_blick::config::FILE_NAME));
    std::fs::copy(source, &dll).unwrap();
    // The file next to the DLL takes precedence. This way the game's real folder stays untouched.
    std::fs::write(&ini, "").unwrap();

    let plugin = Plugin::load(&dll);
    for order in [Order::InputCameraTelemetry, Order::TelemetryInputCamera, Order::InputTelemetryCamera] {
        for fps in [30.0, 60.0, 165.0] {
            drive(&plugin, &ini, order, fps);
        }
    }

    println!("\n== Another game");
    assert_eq!(plugin.init(c"ats"), (sdk::UNSUPPORTED, sdk::UNSUPPORTED));
    plugin.shutdown();
    unsafe { assert!(FreeLibrary(plugin.module) != 0) };
    std::fs::remove_file(&dll).expect("the DLL has to be free after unloading");
    println!("\nAll passed.");
}
