//! Probefahrt ohne Spiel: lädt die fertige DLL und verhält sich ihr gegenüber wie ETS2.
//!
//! Aufruf: `cargo run --release --example probefahrt -- <navi_blick.dll> <leerer Ordner>`
//!
//! Die Kamera und die Übergabe der Eingaben sind so nachgebaut, wie Version 1.62.3.3 sie rechnet.
//! Tastendrücke, Fensterabfrage und Ton werden nur für diese DLL umgebogen: Es wird nichts an
//! Windows geschickt und nichts außerhalb des angegebenen Ordners verändert.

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

// --- Nachgemachte Windows-Funktionen ---------------------------------------------------------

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

/// Ersetzt eine Funktion, die die DLL aus Windows holt, nur in deren eigener Tabelle.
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
    panic!("{function} wird von der DLL nicht benutzt");
}

// --- Die Seite des Spiels --------------------------------------------------------------------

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
    let text = CStr::from_ptr(text).to_str().expect("Protokoll muss UTF-8 sein").to_string();
    println!("      Spielprotokoll: {text}");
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

/// Reihenfolge, in der das Spiel ein Bild abarbeitet. Welche es wirklich ist, weiß ich nicht,
/// deshalb muss das Plugin mit allen zurechtkommen.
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
    /// Letzter Stand jeder Eingabe. Er bleibt stehen, bis das Plugin etwas Neues schickt.
    values: [f32; 4],
    activated: bool,
    /// Summe aller Drehungen, auch solcher, die in der Außenansicht ankommen.
    sum: [f64; 2],
    turned: u32,
}

impl Game {
    unsafe fn poll_input(&mut self) {
        let device = DEVICE.lock().unwrap();
        let d = device.as_ref().unwrap();
        // Nach jeder Änderung fragt das Spiel mit dem Zeichen „erstes im Bild“ von vorn.
        for _ in 0..100 {
            let mut flags = if std::mem::replace(&mut self.activated, true) { 1 } else { 3 };
            let changed = loop {
                let mut event = InputEvent::EMPTY;
                event.index = 77;
                match (d.event)(&mut event, flags, null_mut()) {
                    NOT_FOUND => return,
                    OK => {}
                    e => panic!("Das Spiel würde das Plugin jetzt trennen: {e}"),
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
        panic!("Das Plugin hört nicht auf, Eingaben zu schicken");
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

    /// Drückt eine Tastenkombination 80 Millisekunden lang.
    fn press(&mut self, keys: &[i32]) {
        self.hold(keys);
        KEYS.lock().unwrap().clear();
        self.seconds(0.02);
    }

    /// Ab jetzt sind genau diese Tasten unten.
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
        assert!(off < 0.3, "{what}: {:.2}/{:.2} statt {yaw}/{pitch}", self.yaw, self.pitch);
        assert_eq!(self.zoom, if zoomed { 0.5 } else { 1.0 }, "{what}: Zoom");
        assert_eq!(self.values[..3], [0.0; 3], "{what}: Die Maus muss frei sein");
    }
}

unsafe fn call(event: u32, info: *const c_void) {
    let callback = EVENTS.lock().unwrap()[event as usize];
    callback.unwrap_or_else(|| panic!("Ereignis {event} ist nicht angemeldet"))(event, info, null_mut());
}

fn send_truck(id: &str) {
    let id = CString::new(id).unwrap();
    let text = |name: &'static CStr, value: *const c_char| NamedValue {
        name: name.as_ptr(), index: NIL, _padding: 0,
        value: Value { kind: TYPE_STRING, _padding: 0, data: ValueData { string: value } },
    };
    let mut end = text(c"", null_mut());
    end.name = null_mut();
    let attributes = [text(c"brand_id", c"egal".as_ptr()), text(c"id", id.as_ptr()), end];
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
        assert!(!f.is_null(), "{name:?} fehlt in der DLL");
        std::mem::transmute_copy(&f)
    }

    fn load(dll: &Path) -> Self {
        unsafe {
            let name: Vec<u16> = dll.as_os_str().encode_wide().chain([0]).collect();
            let module = LoadLibraryW(name.as_ptr());
            assert!(!module.is_null(), "Windows lädt die DLL nicht: {}", std::io::Error::last_os_error());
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
            // Das Spiel fängt mit der neuesten Fassung an und geht dann zurück.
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
    println!("\n== {order:?}, {fps} Bilder pro Sekunde");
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
    assert_eq!(g.turned, 0, "Im Menü darf nichts passieren");
    unsafe { call(EVENT_STARTED, null_mut()) };
    g.seconds(0.2);

    // Hin und zurück ohne eigenen Blick.
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(-33.0, -20.0, true, "hin zum üblichen Platz");
    assert!(logged("noch kein Blick gespeichert"));
    let before = g.turned;
    g.seconds(1.0);
    assert_eq!(g.turned, before, "Am Display bleibt die Kamera in Ruhe");

    // Mit der Maus nachrücken und speichern.
    g.look(-28.4, -15.2);
    g.press(&[ALT, P]);
    g.expect(-28.4, -15.2, true, "nach dem Speichern");
    assert!(std::fs::read_to_string(ini).unwrap().contains("[scania.s_2016]\r\nseite = -28.40\r\nhoehe = -15.20"));
    assert_eq!(BEEPS.load(Relaxed), 1);
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(3.0, -8.0, false, "zurück auf die Straße");
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(-28.4, -15.2, true, "hin zum eigenen Blick");
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(3.0, -8.0, false, "wieder zurück");

    // Umkehren mitten in der Fahrt.
    g.press(&[P]);
    g.seconds(0.2);
    assert!(g.values[0] != 0.0);
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(3.0, -8.0, false, "umgekehrt");

    // Pause mitten in der Fahrt: sofort Ruhe, danach geht es weiter.
    g.press(&[P]);
    g.seconds(0.2);
    unsafe { call(EVENT_PAUSED, null_mut()) };
    g.seconds(0.1);
    let before = g.turned;
    g.seconds(1.0);
    assert_eq!(g.turned, before, "Pause");
    unsafe { call(EVENT_STARTED, null_mut()) };
    g.seconds(1.8);
    g.expect(-28.4, -15.2, true, "nach der Pause angekommen");
    g.press(&[P]);
    g.seconds(1.8);

    // Bleiben die Bilder aus, darf der letzte Wert nicht weiterdrehen.
    g.press(&[P]);
    g.seconds(0.2);
    std::thread::sleep(Duration::from_millis(350));
    unsafe { g.poll_input() };
    assert_eq!(g.values, [0.0; 4], "Hänger");
    g.seconds(1.8);
    g.expect(-28.4, -15.2, true, "nach dem Hänger angekommen");
    g.press(&[P]);
    g.seconds(1.8);

    // Außenansicht: Das Plugin merkt es und nimmt die Drehung zurück.
    g.inside = false;
    g.sum = [0.0; 2];
    g.press(&[P]);
    g.seconds(1.8);
    assert!(g.sum[0].abs() < 0.05 && g.sum[1].abs() < 0.05, "Außenkamera verdreht um {:?}", g.sum);
    g.expect(3.0, -8.0, false, "Außenansicht");
    assert!(logged("nur in der Innenansicht"));
    g.inside = true;

    // Ein anderer LKW hat seinen eigenen Blick.
    send_truck("vehicle.volvo.fh_2024");
    g.look(-40.0, -25.0);
    g.press(&[ALT, P]);
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(0.0, -7.0, false, "nach dem Speichern geradeaus");
    send_truck("vehicle.scania.s_2016");
    g.seconds(0.1);
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(-28.4, -15.2, true, "erster LKW behält seinen Blick");
    g.press(&[P]);
    g.seconds(1.8);

    // Mit anderen Zusatztasten gehört das P einem anderen Programm. CabPlay pausiert mit Strg+Alt+P.
    let (before, beeps, saved) = (g.turned, BEEPS.load(Relaxed), std::fs::read(ini).unwrap());
    for others in [&[CTRL, ALT][..], &[CTRL], &[SHIFT], &[SHIFT, ALT], &[WINDOWS]] {
        g.press(&[others, &[P]].concat());
        // Die Zusatztasten gehen zuerst hoch, das P bleibt noch kurz unten.
        g.hold(others);
        g.hold(&[others, &[P]].concat());
        g.hold(&[P]);
        g.press(&[]);
        g.seconds(0.3);
        assert_eq!(g.turned, before, "{others:?} und P bewegt die Kamera");
        assert_eq!(BEEPS.load(Relaxed), beeps, "{others:?} und P speichert");
    }
    assert!(std::fs::read(ini).unwrap() == saved, "Der gespeicherte Blick muss bleiben");

    // Auch nach Alt+P darf das übrige P keine Fahrt auslösen.
    g.press(&[P]);
    g.seconds(1.8);
    g.hold(&[ALT]);
    g.hold(&[ALT, P]);
    g.hold(&[P]);
    g.press(&[]);
    g.seconds(0.3);
    assert_eq!(BEEPS.load(Relaxed), beeps + 1, "Alt+P speichert");
    g.expect(-28.4, -15.2, true, "Alt zuerst losgelassen");
    g.press(&[P]);
    g.seconds(1.8);
    g.expect(0.0, -7.0, false, "danach zurück auf die Straße");

    // Ein anderes Fenster ist vorne.
    IN_FRONT.store(false, Relaxed);
    let before = g.turned;
    g.press(&[P]);
    g.seconds(0.5);
    assert_eq!(g.turned, before, "Tippen in anderen Programmen");
    g.hold(&[P]);
    IN_FRONT.store(true, Relaxed);
    g.hold(&[P]);
    g.press(&[]);
    g.seconds(0.3);
    assert_eq!(g.turned, before, "Das P kam noch aus dem anderen Programm");

    // Andere Taste, im laufenden Spiel eingestellt.
    let text = std::fs::read_to_string(ini).unwrap().replace("taste = P", "taste = F8").replace("zoom = ja", "zoom = nein");
    std::fs::write(ini, text).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    g.seconds(0.1);
    g.press(&[P]);
    g.seconds(0.5);
    assert_eq!(g.turned, before, "die alte Taste gilt nicht mehr");
    g.press(&[0x77]);
    g.seconds(1.8);
    g.expect(-28.4, -15.2, false, "neue Taste, ohne Zoom");
    plugin.shutdown();
}

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    let [source, folder] = &args[..] else { panic!("Aufruf: probefahrt <navi_blick.dll> <leerer Ordner>") };
    std::fs::create_dir_all(folder).unwrap();
    let folder = std::path::absolute(folder).unwrap();
    let (dll, ini) = (folder.join("navi_blick.dll"), folder.join(navi_blick::config::FILE_NAME));
    std::fs::copy(source, &dll).unwrap();
    // Die Datei neben der DLL hat Vorrang. So bleibt der echte Ordner des Spiels unberührt.
    std::fs::write(&ini, "").unwrap();

    let plugin = Plugin::load(&dll);
    for order in [Order::InputCameraTelemetry, Order::TelemetryInputCamera, Order::InputTelemetryCamera] {
        for fps in [30.0, 60.0, 165.0] {
            drive(&plugin, &ini, order, fps);
        }
    }

    println!("\n== Anderes Spiel");
    assert_eq!(plugin.init(c"ats"), (sdk::UNSUPPORTED, sdk::UNSUPPORTED));
    plugin.shutdown();
    unsafe { assert!(FreeLibrary(plugin.module) != 0) };
    std::fs::remove_file(&dll).expect("Die DLL muss nach dem Entladen frei sein");
    println!("\nAlles bestanden.");
}
