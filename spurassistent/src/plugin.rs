//! Connects the assistant to the game: telemetry in, steering out.
//!
//! The game calls everything here from the same thread. The map loads in the background.

use crate::settings::{self, Settings};
use crate::road_map::{load_map, RoadNet, Point};
use crate::controller::{Assistant, Event, Reason, Dims, Measurement, State};
use crate::sdk::*;
use crate::system::{self, WheelButtons, KeyPress, Tone};
use std::f64::consts::TAU;
use std::ffi::{c_char, c_void, CStr, CString};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

/// Slot for each telemetry value. Vectors take up several slots in a row.
#[derive(Clone, Copy)]
#[repr(usize)]
enum Slot {
    Pos = 0, // x, y, z, heading
    Speed = 4,
    Rotation = 5, // x, y, z
    InputValue = 8,
    Effective = 9,
    WheelLeft = 10,
    WheelRight = 11,
    Brake = 12,
    IndicatorLeft = 13,
    IndicatorRight = 14,
    Hazards = 15,
    Trailer = 16,
    Count = 17,
}

static VALUES: [AtomicU64; Slot::Count as usize] = [const { AtomicU64::new(0) }; Slot::Count as usize];
/// What goes to the game next, already in its convention (positive means right)
static STEERING: AtomicU64 = AtomicU64::new(0);
/// Frames since the last calculation. If the telemetry stops, the steering goes to zero.
static SINCE_UPDATE: AtomicU32 = AtomicU32::new(0);
static SENT: AtomicBool = AtomicBool::new(false);
/// Stays in memory after the first loading, even if the game restarts the plugins
static ROAD_MAP: OnceLock<Result<RoadNet, String>> = OnceLock::new();
static PLUGIN: Mutex<Option<Plugin>> = Mutex::new(None);

fn value(p: Slot, offset: usize) -> f64 {
    f64::from_bits(VALUES[p as usize + offset].load(Relaxed))
}

fn put(slot: usize, w: f64) {
    if let Some(p) = VALUES.get(slot) {
        p.store(if w.is_finite() { w } else { 0.0 }.to_bits(), Relaxed);
    }
}

struct Logger {
    file: Option<File>,
    game: Option<LogFn>,
}

impl Logger {
    fn new(folder: &[PathBuf], game: Option<LogFn>) -> Self {
        let file = folder.iter().find_map(|o| File::create(o.join("spurassistent.log")).ok());
        Logger { file, game }
    }

    fn write_line(&mut self, kind: i32, text: &str) {
        if let Some(d) = &mut self.file {
            let _ = writeln!(d, "{text}");
        }
        if let (Some(log), Ok(c)) = (self.game, CString::new(format!("[spurassistent] {text}"))) {
            unsafe { log(kind, c.as_ptr()) };
        }
    }
}

struct Plugin {
    config: Settings,
    log: Logger,
    folder: Vec<PathBuf>,
    assistant: Assistant,
    buttons: Option<WheelButtons>,
    loader: Option<JoinHandle<()>>,
    map_reported: bool,
    pause: bool,
    secs: Option<u64>,
    dt: f64,
    /// Seconds of driving time since the start, for the recording
    clock: f64,
    key: KeyPress,
    presses: u32,
    dims: Dims,
    trailer: f64,
    trip: Option<BufWriter<File>>,
    next_line: f64,
    last_learned: f64,
}

impl Plugin {
    fn launch(log: Option<LogFn>) -> Self {
        let folder: Vec<PathBuf> = system::own_folder().into_iter().chain([std::env::temp_dir()]).collect();
        let mut log = Logger::new(&folder, log);
        log.write_line(LOG_MESSAGE, concat!("Spurassistent ", env!("CARGO_PKG_VERSION")));
        let ini = folder[0].join("spurassistent.ini");
        let (config, hints) = match std::fs::read(&ini) {
            Ok(b) => settings::read_in(&String::from_utf8_lossy(&b)),
            Err(_) => (Settings::default(), vec!["no spurassistent.ini found, using the defaults".into()]),
        };
        for h in hints {
            log.write_line(LOG_WARNING, &h);
        }
        let loader = ROAD_MAP.get().is_none().then(|| {
            std::thread::spawn(|| {
                let net = catch_unwind(|| {
                    let folder = system::game_folder().ok_or("game folder not found")?;
                    let game = crate::archive::Game::open(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
                    load_map(&game, 2)
                });
                let _ = ROAD_MAP.set(net.unwrap_or_else(|_| Err("error while reading the map".into())));
            })
        });
        let buttons =
            (config.wheel_button > 0 || config.report_buttons).then(|| WheelButtons::observe(config.wheel_button));
        Plugin {
            assistant: Assistant::new(config.controller.clone()),
            buttons,
            loader,
            folder,
            log,
            config,
            map_reported: false,
            pause: true,
            secs: None,
            dt: 0.0,
            clock: 0.0,
            key: KeyPress::new(),
            presses: 0,
            dims: Dims::default(),
            trailer: 0.0,
            trip: None,
            next_line: 0.0,
            last_learned: 0.0,
        }
    }

    fn tone(&self, t: Tone) {
        system::play(t, self.config.volume);
    }

    fn announce(&mut self, e: Event) {
        let (kmh, clock) = (value(Slot::Speed, 0) * 3.6, self.clock);
        let place = format!("at {:.0}/{:.0}, {kmh:.0} km/h", value(Slot::Pos, 0), value(Slot::Pos, 2));
        let (text, tone) = match e {
            Event::SwitchedOn => ("switched on".into(), Some(Tone::On)),
            Event::SwitchedOff(Reason::Key) => ("switched off".into(), Some(Tone::Off)),
            Event::SwitchedOff(g) => (format!("switched off: {}", g.text()), Some(Tone::HandOver)),
            Event::TookOver => ("steering".into(), Some(Tone::EarlyWarning)),
            // If you intervene yourself, you know it and need no alarm
            Event::HandedOver(g @ (Reason::Steer | Reason::Brake | Reason::Indicator)) => {
                (format!("hands over: {}", g.text()), Some(Tone::Off))
            }
            Event::HandedOver(g @ Reason::Pause) => (format!("hands over: {}", g.text()), None),
            Event::HandedOver(g) => (format!("hands over: {}", g.text()), Some(Tone::HandOver)),
            Event::EarlyWarning(g) => (format!("about to hand over: {}", g.text()), Some(Tone::EarlyWarning)),
            Event::TooFast => ("too fast for the next bend".into(), Some(Tone::EarlyWarning)),
        };
        self.log.write_line(LOG_MESSAGE, &format!("{clock:8.1} s  {text}  ({place})"));
        if let Some(t) = tone {
            self.tone(t);
        }
    }

    fn halt_all(&mut self, reason: Reason) {
        STEERING.store(0, Relaxed);
        if let Some(e) = self.assistant.halt_all(reason) {
            self.announce(e);
        }
    }

    fn toggled(&mut self) -> bool {
        let fresh = self.config.key.is_some_and(|t| self.key.fresh(&t));
        let mut button = false;
        let mut reported = None;
        if let Some(k) = &self.buttons {
            let d = k.presses.load(Relaxed);
            button = d != self.presses;
            self.presses = d;
            let nr = k.latest.swap(0, Relaxed);
            reported = (self.config.report_buttons && nr > 0).then_some(nr);
        }
        if let Some(nr) = reported {
            self.log.write_line(LOG_MESSAGE, &format!("steering wheel button {nr} pressed"));
        }
        fresh || button
    }

    /// Once per frame, after all telemetry values have arrived
    fn frame(&mut self) {
        if !self.map_reported {
            if let Some(k) = ROAD_MAP.get() {
                self.map_reported = true;
                match k {
                    Ok(n) => {
                        self.log.write_line(LOG_MESSAGE, &format!("map read: {}", n.report));
                        if self.config.on_at_start && self.assistant.state() == State::Off {
                            let e = self.assistant.toggle();
                            self.announce(e);
                        }
                    }
                    Err(e) => self.log.write_line(LOG_ERROR, &format!("cannot read the map, the assistant stays off: {e}")),
                }
            }
        }
        if self.toggled() {
            match ROAD_MAP.get() {
                Some(Ok(_)) => {
                    let e = self.assistant.toggle();
                    self.announce(e);
                }
                _ => {
                    self.log.write_line(LOG_WARNING, "the map is not ready yet");
                    self.tone(Tone::HandOver);
                }
            }
        }
        let Some(Ok(net)) = ROAD_MAP.get() else { return };
        // Sometimes the game draws a frame without any time having passed
        if self.pause || self.dt <= 0.0 {
            return;
        }
        let dt = std::mem::take(&mut self.dt);
        self.clock += dt;
        self.dims.trailer = if value(Slot::Trailer, 0) > 0.5 { self.trailer } else { 0.0 };
        self.assistant.dims = self.dims;
        let indicator = [Slot::IndicatorLeft, Slot::IndicatorRight, Slot::Hazards].iter().any(|&p| value(p, 0) > 0.5);
        let m = Measurement {
            dt,
            pos: Point { x: value(Slot::Pos, 0), y: value(Slot::Pos, 1), z: value(Slot::Pos, 2) },
            heading: crate::road_map::norm(value(Slot::Pos, 3) * TAU),
            speed: value(Slot::Speed, 0),
            yaw_rate: value(Slot::Rotation, 1) * TAU,
            steering_input: value(Slot::InputValue, 0),
            steering_effective: value(Slot::Effective, 0),
            wheel_angle: (value(Slot::WheelLeft, 0) + value(Slot::WheelRight, 0)) * 0.5 * TAU,
            brake: value(Slot::Brake, 0),
            indicator,
        };
        let out = self.assistant.step(&m, net);
        // The telemetry counts left as positive, the steering input of the game counts right
        STEERING.store((-out.steering).to_bits(), Relaxed);
        SINCE_UPDATE.store(0, Relaxed);
        if let Some(e) = out.event {
            self.announce(e);
        }
        if self.clock - self.last_learned > 120.0 && out.state == State::Steers {
            self.last_learned = self.clock;
            let (k, u) = self.assistant.learned();
            self.log.write_line(LOG_MESSAGE, &format!("{:8.1} s  learned: steer ratio {k:.3}, understeer {u:.5}", self.clock));
        }
        if self.config.recording && self.clock >= self.next_line {
            self.next_line = self.clock + 0.1;
            self.record(&m, &out);
        }
    }

    fn record(&mut self, m: &Measurement, out: &crate::controller::Output) {
        if self.trip.is_none() {
            let file = self.folder.iter().find_map(|o| File::create(o.join("spurassistent_trip.csv")).ok());
            let Some(mut d) = file.map(BufWriter::new) else {
                self.config.recording = false;
                return;
            };
            let _ = writeln!(d, "time_s,x,y,z,heading,kmh,yaw_rate,input,effective,wheel_angle,brake,indicator,state,sent,person,left_m,rest_m,steer_ratio,understeer");
            self.trip = Some(d);
        }
        let (k, u) = self.assistant.learned();
        let l = out.position.unwrap_or_default();
        if let Some(d) = &mut self.trip {
            let _ = writeln!(
                d,
                "{:.2},{:.2},{:.2},{:.2},{:.4},{:.1},{:.4},{:.4},{:.4},{:.4},{:.2},{},{:?},{:.4},{:.4},{:.3},{:.0},{:.3},{:.5}",
                self.clock, m.pos.x, m.pos.y, m.pos.z, m.heading, m.speed * 3.6, m.yaw_rate, m.steering_input,
                m.steering_effective, m.wheel_angle, m.brake, m.indicator as u8, out.state, out.steering,
                self.assistant.person(), l.left, l.rest, k, u
            );
        }
    }

    /// Dimensions of truck and trailer, they arrive on loading and with every change
    fn configuration(&mut self, id: &str, attributes: &[(String, u32, Value)]) {
        let bool_ = |name: &str, i: u32| {
            attributes.iter().any(|m| m.0 == name && m.1 == i && m.2.kind == BOOL && unsafe { m.2.content.bool_ } != 0)
        };
        // in the vehicle z points to the rear
        let z = |m: &(String, u32, Value)| (m.2.kind == FVECTOR).then(|| unsafe { m.2.content.fvector }[2] as f64);
        let wheels: Vec<(u32, f64)> =
            attributes.iter().filter(|m| m.0 == "wheel.position").filter_map(|m| Some((m.1, z(m)?))).collect();
        let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
        if id == "truck" {
            let (steered, rigid): (Vec<(u32, f64)>, Vec<(u32, f64)>) =
                wheels.iter().copied().partition(|r| bool_("wheel.steerable", r.0));
            let rigid: Vec<f64> = rigid.iter().map(|r| r.1).collect();
            let Some(rear) = mean(&rigid) else { return };
            // Steered rear axles do not count as front axle
            let front: Vec<f64> = steered.iter().map(|r| r.1).filter(|&z| z < rear).collect();
            let Some(front) = mean(&front) else { return };
            self.dims = Dims { front_axle: -front, rear_axle: -rear, trailer: 0.0 };
            self.halt_all(Reason::Relocated);
            let text = format!("truck: wheelbase {:.2} m, rear axle {:.2} m behind the origin", rear - front, rear);
            self.log.write_line(LOG_MESSAGE, &text);
        } else if id == "trailer.0" || id == "trailer" {
            let hook = attributes.iter().find(|m| m.0 == "hook.position").and_then(z);
            let axles = mean(&wheels.iter().map(|r| r.1).collect::<Vec<_>>());
            let new = match (hook, axles) {
                (Some(h), Some(a)) => (a - h).clamp(0.0, 14.0),
                _ => 0.0,
            };
            if (new - self.trailer).abs() > 0.01 {
                self.trailer = new;
                self.log.write_line(LOG_MESSAGE, &format!("trailer: {new:.1} m from the kingpin to the axles"));
            }
        }
    }

    fn finish(mut self) {
        STEERING.store(0, Relaxed);
        // Both threads have to be finished before the game unloads the DLL
        if let Some(l) = self.loader.take() {
            let _ = l.join();
        }
        self.buttons = None;
        system::stille();
        self.log.write_line(LOG_MESSAGE, "finished");
    }
}

/// An error in the plugin only switches off the assistant and never the game
fn guarded<R>(substitute: R, f: impl FnOnce() -> R) -> R {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        STEERING.store(0, Relaxed);
        substitute
    })
}

fn with_plugin(f: impl FnOnce(&mut Plugin)) {
    guarded((), || {
        // After an error the lock stays poisoned and so the plugin stays off
        if let Ok(mut p) = PLUGIN.try_lock() {
            if let Some(p) = p.as_mut() {
                f(p);
            }
        }
    });
}

unsafe fn text<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        ""
    } else {
        CStr::from_ptr(p).to_str().unwrap_or("")
    }
}

unsafe extern "system" fn channel(_: *const c_char, _: u32, w: *const Value, context: *mut c_void) {
    let Some(w) = w.as_ref() else { return };
    let slot = context as usize;
    match w.kind {
        BOOL => put(slot, (w.content.bool_ != 0) as u8 as f64),
        FLOAT => put(slot, w.content.float as f64),
        FVECTOR => (0..3).for_each(|i| put(slot + i, w.content.fvector[i] as f64)),
        DPLACEMENT => {
            let d = w.content.dplacement;
            (0..3).for_each(|i| put(slot + i, d.pos[i]));
            put(slot + 3, d.position[0] as f64);
        }
        _ => {}
    }
}

unsafe extern "system" fn event(kind: u32, info: *const c_void, _: *mut c_void) {
    with_plugin(|p| match kind {
        EVENT_FRAME_START => {
            if let Some(f) = (info as *const FrameStart).as_ref() {
                let now = f.simulation_time_without_pause;
                if let Some(old) = p.secs.replace(now) {
                    p.dt += now.saturating_sub(old) as f64 * 1e-6;
                    // After a long hang, do not pretend that driving went on normally
                    if p.dt > 0.5 {
                        p.dt = 0.0;
                        p.halt_all(Reason::Relocated);
                    }
                }
            }
        }
        EVENT_FRAME_END => p.frame(),
        EVENT_PAUSED => {
            p.pause = true;
            p.halt_all(Reason::Pause);
        }
        EVENT_STARTED => p.pause = false,
        EVENT_CONFIGURATION => {
            if let Some(k) = (info as *const Configuration).as_ref() {
                let mut attributes = Vec::new();
                let mut m = k.attributes;
                while !m.is_null() && !(*m).name.is_null() && attributes.len() < 4096 {
                    attributes.push((text((*m).name).to_string(), (*m).index, (*m).value));
                    m = m.add(1);
                }
                p.configuration(text(k.id), &attributes);
            }
        }
        _ => {}
    });
}

#[no_mangle]
pub unsafe extern "system" fn scs_telemetry_init(version: u32, start: *const TelemetryInit) -> ResultCode {
    guarded(GENERIC_ERROR, || {
        let Some(s) = start.as_ref().filter(|_| matches!(version, TELEMETRY_1_00 | TELEMETRY_1_01)) else {
            return UNSUPPORTED;
        };
        if text(s.common.game_id) != "eut2" {
            return UNSUPPORTED; // the map only fits Euro Truck Simulator 2
        }
        let mut plugin = Plugin::launch(s.common.log);
        let mut missing = Vec::new();
        for e in
            [EVENT_FRAME_START, EVENT_FRAME_END, EVENT_PAUSED, EVENT_STARTED, EVENT_CONFIGURATION]
        {
            if (s.event_on)(e, event, null_mut()) != OK {
                missing.push(format!("event {e}"));
            }
        }
        let channels: [(&CStr, u32, u32, Slot, bool); 12] = [
            (c"truck.world.placement", NIL, DPLACEMENT, Slot::Pos, true),
            (c"truck.speed", NIL, FLOAT, Slot::Speed, true),
            (c"truck.local.velocity.angular", NIL, FVECTOR, Slot::Rotation, true),
            (c"truck.input.steering", NIL, FLOAT, Slot::InputValue, true),
            (c"truck.effective.steering", NIL, FLOAT, Slot::Effective, true),
            (c"truck.wheel.steering", 0, FLOAT, Slot::WheelLeft, true),
            (c"truck.wheel.steering", 1, FLOAT, Slot::WheelRight, true),
            (c"truck.input.brake", NIL, FLOAT, Slot::Brake, true),
            (c"truck.lblinker", NIL, BOOL, Slot::IndicatorLeft, true),
            (c"truck.rblinker", NIL, BOOL, Slot::IndicatorRight, true),
            (c"truck.hazard.warning", NIL, BOOL, Slot::Hazards, false),
            (c"trailer.connected", NIL, BOOL, Slot::Trailer, false),
        ];
        for (name, index, kind, slot, required) in channels {
            let r = (s.channel_on)(name.as_ptr(), index, kind, 0, channel, slot as usize as *mut c_void);
            if r != OK && required {
                missing.push(format!("{} ({r})", name.to_string_lossy()));
            }
        }
        if !missing.is_empty() {
            plugin.log.write_line(LOG_ERROR, &format!("the game does not provide all values, the plugin stays off: {}", missing.join(", ")));
            plugin.finish();
            return GENERIC_ERROR;
        }
        match PLUGIN.lock() {
            Ok(mut p) => *p = Some(plugin),
            Err(_) => return GENERIC_ERROR,
        }
        OK
    })
}

#[no_mangle]
pub unsafe extern "system" fn scs_telemetry_shutdown() {
    guarded((), || {
        // Shut down cleanly even after an error, so that no thread keeps running in the unloaded DLL
        let p = PLUGIN.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(p) = p {
            p.finish();
        }
    });
}

unsafe extern "system" fn input(out: *mut InputEvent, flags: u32, _: *mut c_void) -> ResultCode {
    if flags & FIRST_IN_FRAME != 0 {
        SENT.store(false, Relaxed);
        if SINCE_UPDATE.fetch_add(1, Relaxed) > 20 {
            STEERING.store(0, Relaxed);
            SINCE_UPDATE.store(21, Relaxed);
        }
    }
    let Some(out) = out.as_mut() else { return NOT_FOUND };
    if SENT.swap(true, Relaxed) {
        return NOT_FOUND;
    }
    out.input_value = 0;
    out.content.float = (f64::from_bits(STEERING.load(Relaxed)) as f32).clamp(-1.0, 1.0);
    OK
}

#[no_mangle]
pub unsafe extern "system" fn scs_input_init(version: u32, start: *const InputInit) -> ResultCode {
    guarded(GENERIC_ERROR, || {
        let Some(s) = start.as_ref().filter(|_| version == INPUT_1_00) else { return UNSUPPORTED };
        if text(s.common.game_id) != "eut2" {
            return UNSUPPORTED;
        }
        let input_value = InputValue { name: c"steering".as_ptr(), display_name: c"Steering".as_ptr(), kind: FLOAT, _fill: 0 };
        let device = Device {
            name: c"spurassistent".as_ptr(),
            display_name: c"Spurassistent".as_ptr(),
            kind: DEVICE_SEMANTICAL,
            count: 1,
            inputs: &input_value,
            context: null_mut(),
            active: None,
            event: input,
        };
        (s.device_on)(&device)
    })
}

#[no_mangle]
pub extern "system" fn scs_input_shutdown() {
    STEERING.store(0, Relaxed);
}
