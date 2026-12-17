//! Plays the game: loads the finished DLL, registers like Euro Truck Simulator 2, provides the telemetry of
//! a simulated truck and drives with the steering that comes back.
//!
//! Usage: test_run <DLL> <game folder> <empty work folder>

use spurassistent::archive::Game;
use spurassistent::vehicle::{Drive, Truck, Rng, DT, Wheel};
use spurassistent::road_map::{load_map, RoadNet, LaneNr, Point};
use spurassistent::sdk::*;
use spurassistent::lane::{Route, RouteEnd};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
    fn VirtualProtect(pos: *mut c_void, length: usize, protection: u32, old: *mut u32) -> i32;
}

// ---------- Fake keyboard ----------

const SHIFT: i32 = 0x10;
const CTRL: i32 = 0x11;
const ALT: i32 = 0x12;
const WINDOWS: i32 = 0x5B;
const F8: i32 = 0x77;

static KEYS: Mutex<Vec<i32>> = Mutex::new(Vec::new());
static IN_GAME: AtomicBool = AtomicBool::new(true);

unsafe extern "system" fn key_down(code: i32) -> i16 {
    if KEYS.lock().unwrap().contains(&code) { i16::MIN } else { 0 }
}

/// The window in front belongs to the game (that is, to this program) or to another one
unsafe extern "system" fn window_process(_: *mut c_void, process_id: *mut u32) -> u32 {
    *process_id = if IN_GAME.load(Relaxed) { std::process::id() } else { 4 };
    1
}

/// Redirects a Windows function that the DLL uses to an own one. Only in this program.
unsafe fn redirect(module: *mut c_void, function: &CStr, goal: *const c_void) {
    let base = module as *mut u8;
    let number = |pos: usize| base.add(pos).cast::<u32>().read_unaligned() as usize;
    let mut item = number(number(0x3C) + 24 + 112 + 8);
    while number(item + 12) != 0 {
        let (names, slots) = (number(item), number(item + 16));
        for i in 0.. {
            let name = base.add(names + i * 8).cast::<u64>().read_unaligned();
            if name == 0 {
                break;
            }
            if name >> 63 == 0 && CStr::from_ptr(base.add(name as usize + 2).cast()) == function {
                let slot = base.add(slots + i * 8).cast::<*const c_void>();
                let mut old = 0;
                assert!(VirtualProtect(slot.cast(), 8, 4, &mut old) != 0);
                slot.write(goal);
                VirtualProtect(slot.cast(), 8, old, &mut old);
                return;
            }
        }
        item += 20;
    }
    panic!("the DLL does not use {function:?}");
}

#[derive(Default)]
struct Host {
    events: HashMap<u32, (Option<EventFn>, usize)>,
    channels: HashMap<(String, u32), (ChannelFn, usize, u32)>,
    device: Option<unsafe extern "system" fn(*mut InputEvent, u32, *mut c_void) -> ResultCode>,
    device_kind: u32,
    device_input: String,
    messages: Vec<String>,
}

thread_local! {
    static HOST: RefCell<Host> = RefCell::default();
}

fn host<R>(f: impl FnOnce(&mut Host) -> R) -> R {
    HOST.with(|w| f(&mut w.borrow_mut()))
}

unsafe fn text(p: *const c_char) -> String {
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

unsafe extern "system" fn log(_: i32, t: *const c_char) {
    let t = text(t);
    println!("    {t}");
    host(|w| w.messages.push(t));
}
unsafe extern "system" fn event_on(e: u32, f: EventFn, k: *mut c_void) -> ResultCode {
    host(|w| w.events.insert(e, (Some(f), k as usize)));
    OK
}
unsafe extern "system" fn event_off(e: u32) -> ResultCode {
    host(|w| w.events.remove(&e));
    OK
}
unsafe extern "system" fn channel_on(n: *const c_char, i: u32, kind: u32, _: u32, f: ChannelFn, k: *mut c_void) -> ResultCode {
    host(|w| w.channels.insert((text(n), i), (f, k as usize, kind)));
    OK
}
unsafe extern "system" fn channel_off(n: *const c_char, i: u32, _: u32) -> ResultCode {
    host(|w| w.channels.remove(&(text(n), i)));
    OK
}
unsafe extern "system" fn device_on(g: *const Device) -> ResultCode {
    let g = &*g;
    host(|w| {
        w.device = Some(g.event);
        w.device_kind = g.kind;
        w.device_input = format!("{} / {} ({} input)", text(g.name), text((*g.inputs).name), g.count);
    });
    OK
}

fn event(e: u32, info: *const c_void) {
    if let Some((Some(f), k)) = host(|w| w.events.get(&e).copied()) {
        unsafe { f(e, info, k as *mut c_void) };
    }
}

fn channel(name: &str, index: u32, w: Value) {
    if let Some((f, k, kind)) = host(|x| x.channels.get(&(name.to_string(), index)).copied()) {
        assert_eq!(kind, w.kind, "value type of {name}");
        let n = CString::new(name).unwrap();
        unsafe { f(n.as_ptr(), index, &w, k as *mut c_void) };
    }
}

fn number(x: f64) -> Value {
    Value::new(FLOAT, ValueContent { float: x as f32 })
}

fn switch(x: bool) -> Value {
    Value::new(BOOL, ValueContent { bool_: x as u8 })
}

/// Asks for the steering like the game does: until nothing more comes. Positive means right.
fn fetch_steering() -> f64 {
    let f = host(|w| w.device).expect("no input device registered");
    let (mut value, mut flags) = (0.0, FIRST_IN_FRAME);
    for _ in 0..10 {
        let mut e = InputEvent { input_value: 99, content: InputContent { _size: [0.0; 6] } };
        match unsafe { f(&mut e, flags, null_mut()) } {
            OK => {
                assert_eq!(e.input_value, 0);
                value = unsafe { e.content.float } as f64;
            }
            NOT_FOUND => return value,
            r => panic!("input device reports error {r}"),
        }
        flags = 0;
    }
    panic!("input device does not stop sending");
}

struct Run {
    trip: Drive,
    chance: Rng,
    secs: u64,
    hand: f64,
    brake: f64,
    indicator: bool,
    plugin: f64,
    /// Nobody holds the steering wheel, only its force feedback moves it
    released: Option<Wheel>,
    /// The game does not accept the steering of the DLL
    deaf: bool,
    longest_frame: Duration,
}

impl Run {
    fn frame(&mut self) {
        if let Some(w) = self.released.filter(|_| self.plugin != 0.0) {
            self.hand = w.turn(self.hand, self.trip.steering, self.trip.speed, DT);
        }
        let accepted = if self.deaf { 0.0 } else { self.plugin };
        let f = &self.trip;
        let input_value = (self.hand + accepted).clamp(-1.0, 1.0);
        let m = f.measurement(input_value, &mut self.chance);
        let u = std::f64::consts::TAU;
        self.secs += (DT * 1e6) as u64;
        let start = FrameStart::new(self.secs);
        let t = Instant::now();
        event(EVENT_FRAME_START, &start as *const _ as *const c_void);
        let heading = (m.heading / u).rem_euclid(1.0);
        channel("truck.world.placement", NIL, Value::placement([m.pos.x, m.pos.y, m.pos.z], [heading as f32, 0.0, 0.0]));
        channel("truck.speed", NIL, number(m.speed));
        let spin = [0.0, (m.yaw_rate / u) as f32, 0.0];
        channel("truck.local.velocity.angular", NIL, Value::new(FVECTOR, ValueContent { fvector: spin }));
        channel("truck.input.steering", NIL, number(input_value));
        channel("truck.effective.steering", NIL, number(m.steering_effective));
        channel("truck.wheel.steering", 0, number(m.wheel_angle / u));
        channel("truck.wheel.steering", 1, number(m.wheel_angle / u));
        channel("truck.input.brake", NIL, number(self.brake));
        channel("truck.lblinker", NIL, switch(self.indicator));
        event(EVENT_FRAME_END, std::ptr::null());
        self.plugin = -fetch_steering();
        self.longest_frame = self.longest_frame.max(t.elapsed());
        let accepted = if self.deaf { 0.0 } else { self.plugin };
        self.trip.step((self.hand + accepted).clamp(-1.0, 1.0), 0.0);
    }
}

fn configuration(id: &str, attributes: &[(&CStr, u32, Value)]) {
    let mut list: Vec<NamedValue> =
        attributes.iter().map(|m| NamedValue::new(m.0.as_ptr(), m.1, m.2)).collect();
    list.push(NamedValue::new(std::ptr::null(), NIL, number(0.0)));
    let id = CString::new(id).unwrap();
    let k = Configuration { id: id.as_ptr(), attributes: list.as_ptr() };
    event(EVENT_CONFIGURATION, &k as *const _ as *const c_void);
}

fn vector(z: f64) -> Value {
    Value::new(FVECTOR, ValueContent { fvector: [0.0, 0.0, z as f32] })
}

/// Motorway lane with enough free road ahead whose course meets the condition. The condition gets the route
/// and the place on it.
fn stretch(net: &RoadNet, length: f64, fits: impl Fn(&Route, f64) -> bool) -> LaneNr {
    (0..net.roads.len() as u32)
        .map(|piece| LaneNr { piece, under: 0 })
        .find(|&nr| {
            let (p, w) = net.bend(nr).point_at(0.5);
            net.kind_name(nr).contains("hw 2 lanes")
                && Route::begin(net, &p, w).is_some_and(|mut rt| {
                    rt.lengthen(net, &p, length + 300.0);
                    rt.end == RouteEnd::Pending && fits(&rt, rt.position(&p).s)
                })
        })
        .expect("no suitable motorway found")
}
struct Check(usize);

impl Check {
    fn expect_true(&mut self, good: bool, what: &str) {
        println!("{}  {what}", if good { "PASSED" } else { "FAILED" });
        self.0 += !good as usize;
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, dll, game_folder, work_dir] = args.as_slice() else {
        panic!("usage: test_run <DLL> <game folder> <work folder>")
    };
    let work_dir = Path::new(work_dir);
    std::fs::create_dir_all(work_dir).expect("work folder");
    let duplicate = work_dir.join("spurassistent.dll");
    std::fs::copy(dll, &duplicate).expect("copy the DLL");
    std::fs::write(work_dir.join("spurassistent.ini"), "on_at_start = 1\nvolume = 0\nrecording = 1\nreport_buttons = 1\n").unwrap();
    std::env::set_var("SPURASSISTENT_GAME_FOLDER", game_folder);

    let net = load_map(&Game::open(Path::new(game_folder)).expect("game"), 4).expect("map");
    let start = stretch(&net, 2500.0, |rt, s| {
        (1.0 / 700.0..1.0 / 350.0).contains(&rt.strongest_curvature(s, s + 2500.0))
    });
    let straight = stretch(&net, 900.0, |rt, s| rt.strongest_curvature(s, s + 900.0) < 1.0 / 5000.0);
    let curve = stretch(&net, 500.0, |rt, s| {
        (0..35).all(|i| (1.0 / 700.0..1.0 / 400.0).contains(&rt.curvature(s + 10.0 * i as f64).abs()))
    });
    let mut p = Check(0);

    let wide: Vec<u16> = duplicate.to_string_lossy().encode_utf16().chain([0]).collect();
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    p.expect_true(!module.is_null(), "the DLL loads");
    unsafe {
        redirect(module, c"GetAsyncKeyState", key_down as *const c_void);
        redirect(module, c"GetWindowThreadProcessId", window_process as *const c_void);
    }
    let address = |n: &CStr| unsafe { GetProcAddress(module, n.as_ptr()) };
    let names = [c"scs_telemetry_init", c"scs_telemetry_shutdown", c"scs_input_init", c"scs_input_shutdown"];
    p.expect_true(names.iter().all(|n| !address(n).is_null()), "all four entry points of the SDK are there");
    type TInit = unsafe extern "system" fn(u32, *const TelemetryInit) -> ResultCode;
    type EInit = unsafe extern "system" fn(u32, *const InputInit) -> ResultCode;
    type End = unsafe extern "system" fn();
    let (t_init, e_init, t_end, e_end): (TInit, EInit, End, End) = unsafe {
        (
            std::mem::transmute::<*mut c_void, TInit>(address(names[0])),
            std::mem::transmute::<*mut c_void, EInit>(address(names[2])),
            std::mem::transmute::<*mut c_void, End>(address(names[1])),
            std::mem::transmute::<*mut c_void, End>(address(names[3])),
        )
    };
    let common = |id: &'static CStr| Common {
        game_name: c"Test run".as_ptr(),
        game_id: id.as_ptr(),
        game_version: 0x0001_0013,
        _fill: 0,
        log: Some(log),
    };
    let telemetry = |id| TelemetryInit { common: common(id), event_on, event_off, channel_on, channel_off };
    let input = |id| InputInit { common: common(id), device_on };

    unsafe {
        p.expect_true(t_init(0x0002_0000, &telemetry(c"eut2")) == UNSUPPORTED, "an unknown SDK version is refused");
        p.expect_true(t_init(TELEMETRY_1_01, &telemetry(c"ats")) == UNSUPPORTED, "another game is refused");
        p.expect_true(e_init(INPUT_1_00, &input(c"eut2")) == OK, "input device registered");
        let t = Instant::now();
        p.expect_true(t_init(TELEMETRY_1_01, &telemetry(c"eut2")) == OK, "telemetry registered");
        p.expect_true(t.elapsed() < Duration::from_millis(100), "the start of the game is not held up, the map loads in the background");
    }
    let (kind, name) = host(|w| (w.device_kind, w.device_input.clone()));
    p.expect_true(kind == DEVICE_SEMANTICAL && name.contains("steering"), &format!("the device steers without any key binding: {name}"));

    let truck = Truck::normal();
    configuration(
        "truck",
        &[
            (c"wheels.count", NIL, Value::new(U32, ValueContent { u32_: 4 })),
            (c"wheel.position", 0, vector(-truck.dims.front_axle)),
            (c"wheel.steerable", 0, switch(true)),
            (c"wheel.position", 1, vector(-truck.dims.front_axle)),
            (c"wheel.steerable", 1, switch(true)),
            (c"wheel.position", 2, vector(-truck.dims.rear_axle)),
            (c"wheel.steerable", 2, switch(false)),
            (c"wheel.position", 3, vector(-truck.dims.rear_axle)),
            (c"wheel.steerable", 3, switch(false)),
        ],
    );
    configuration("trailer.0", &[(c"hook.position", NIL, vector(-4.0)), (c"wheel.position", 0, vector(3.8))]);
    channel("trailer.connected", NIL, switch(true));

    let (pos, w) = net.bend(start).point_at(0.5);
    println!("Route: {} at {:.0}/{:.0}", net.kind_name(start), pos.x, pos.z);
    let mut l = Run {
        trip: Drive::new(truck, pos, w, 80.0 / 3.6),
        chance: Rng(77),
        secs: 1_000_000,
        hand: 0.0,
        brake: 0.0,
        indicator: false,
        plugin: 0.0,
        released: None,
        deaf: false,
        longest_frame: Duration::ZERO,
    };
    // Wait until the map is there. Until then the game is paused, so no driving time passes.
    let t = Instant::now();
    while !host(|w| w.messages.iter().any(|m| m.contains("map read"))) && t.elapsed() < Duration::from_secs(60) {
        event(EVENT_FRAME_START, &FrameStart::new(l.secs) as *const _ as *const c_void);
        event(EVENT_FRAME_END, std::ptr::null());
        assert_eq!(fetch_steering(), 0.0);
        std::thread::sleep(Duration::from_millis(16));
    }
    p.expect_true(t.elapsed() < Duration::from_secs(60), &format!("map read after {:.1} s", t.elapsed().as_secs_f64()));
    event(EVENT_STARTED, std::ptr::null());

    // 100 seconds of motorway
    let measure = |l: &mut Run, seconds: f64| {
        let mut route = Route::begin(&net, &l.trip.pos, l.trip.heading).expect("lane");
        let mut largest: f64 = 0.0;
        let mut steers_for = 0;
        for _ in 0..(seconds / DT) as usize {
            steers_for += (l.plugin != 0.0) as usize;
            // The person keeps steering until the assistant has taken over, and then lets go
            if steers_for > 24 && l.released.is_none() {
                l.hand *= (-DT / 0.15f64).exp();
            }
            l.frame();
            let rear = l.trip.place(l.trip.truck.dims.rear_axle);
            route.lengthen(&net, &rear, 100.0);
            let g = route.position(&rear);
            let points = route.support_points();
            l.trip.pos.y = points[((g.s / 2.0) as usize).min(points.len() - 1)].y;
            largest = largest.max(g.left.abs());
        }
        largest
    };
    let d = measure(&mut l, 100.0);
    p.expect_true(d < 0.5, &format!("100 s of motorway with the finished DLL, largest deviation {d:.2} m"));
    p.expect_true(l.plugin != 0.0, "the DLL steers");
    p.expect_true(
        l.longest_frame < Duration::from_millis(8),
        &format!("longest computing time in one frame: {:.2} ms", l.longest_frame.as_secs_f64() * 1000.0),
    );

    // Interventions: time until the steering of the DLL is at zero
    let still = |l: &mut Run| {
        let mut n = 0;
        while l.plugin != 0.0 && n < 600 {
            l.frame();
            n += 1;
        }
        n as f64 * DT
    };
    let relocate = |l: &mut Run, nr: LaneNr| {
        (l.brake, l.indicator) = (0.0, false);
        let (pos, w) = net.bend(nr).point_at(0.5);
        l.trip = Drive::new(Truck::normal(), pos, w, 80.0 / 3.6);
        let rt = Route::begin(&net, &pos, w).expect("lane");
        l.hand = l.trip.settled(rt.curvature(rt.position(&pos).s));
        measure(l, 7.0)
    };
    relocate(&mut l, straight);
    p.expect_true(l.plugin != 0.0, "takes over again after a change of place");
    l.indicator = true;
    let t = still(&mut l);
    p.expect_true(t < 0.8, &format!("indicator: steering handed over after {t:.2} s"));
    l.indicator = false;
    let d = measure(&mut l, 6.0);
    p.expect_true(l.plugin != 0.0 && d < 0.5, "takes over again by itself afterwards");
    l.brake = 0.4;
    let t = still(&mut l);
    p.expect_true(t < 0.8, &format!("brake: steering handed over after {t:.2} s"));
    l.brake = 0.0;
    let d = measure(&mut l, 6.0);
    p.expect_true(l.plugin != 0.0 && d < 0.5, "takes over again after that too");

    // Without any steering in the middle of the bend the truck drives straight on. In a tight bend taking over
    // would come too late, then the assistant has to stay out of it. If it does take over, it has to catch the
    // truck before the wheels reach the line.
    let (pos, w) = net.bend(curve).point_at(0.5);
    l.trip = Drive::new(Truck::normal(), pos, w, 80.0 / 3.6);
    let mut route = Route::begin(&net, &pos, w).expect("lane");
    let (mut took_over, mut largest) = (false, 0.0f64);
    for _ in 0..300 {
        l.frame();
        took_over |= l.plugin != 0.0;
        if took_over {
            route.lengthen(&net, &l.trip.pos, 100.0);
            largest = largest.max(route.position(&l.trip.pos).left.abs());
        }
    }
    p.expect_true(
        !took_over || (l.plugin != 0.0 && largest < 0.85),
        &match took_over {
            true => format!("truck driving out of the bend: takes over and catches it, largest deviation {largest:.2} m"),
            false => "truck driving out of the bend: does not take over".to_string(),
        },
    );
    let d = relocate(&mut l, curve);
    p.expect_true(l.plugin != 0.0 && d < 0.5, &format!("takes over in a bend in which the person steers, largest deviation {d:.2} m"));
    let d = measure(&mut l, 1.5);
    p.expect_true(l.plugin != 0.0 && d < 0.3, &format!("then holds the bend, largest deviation {d:.2} m"));
    // Only measured: this is how little time is left if it hands over in a bend and nobody steers
    let mut route = Route::begin(&net, &l.trip.pos, l.trip.heading).expect("lane");
    let radius = 1.0 / route.curvature(route.position(&l.trip.pos).s).abs();
    l.indicator = true;
    let mut n = 0;
    while n < 600 && route.position(&l.trip.pos).left.abs() < 1.0 {
        l.frame();
        route.lengthen(&net, &l.trip.pos, 100.0);
        n += 1;
    }
    println!("MEASURED  indicator in a bend with a radius of {radius:.0} m, nobody steers: wheels at the line after {:.1} s", n as f64 * DT);

    relocate(&mut l, straight);
    p.expect_true(l.plugin != 0.0, "takes over again on a straight road");
    l.hand = 0.06;
    let t = still(&mut l);
    p.expect_true(t < 0.8, &format!("steering wheel: steering handed over after {t:.2} s"));

    // Keys: each step names the keys held down, whether the game is in front, and for how many frames this
    // applies
    relocate(&mut l, straight);
    let switched = || host(|w| w.messages.iter().filter(|m| m.contains("switched")).count());
    let press = |l: &mut Run, sequence: &[(&[i32], bool, usize)]| {
        let previous = switched();
        for &(keys, front, frames) in sequence.iter().chain([&(&[][..], true, 3)]) {
            *KEYS.lock().unwrap() = keys.to_vec();
            IN_GAME.store(front, Relaxed);
            (0..frames).for_each(|_| l.frame());
        }
        switched() - previous
    };
    for (name, modifiers) in [("Ctrl", CTRL), ("Alt", ALT), ("Shift", SHIFT), ("Windows", WINDOWS)] {
        let n = press(&mut l, &[(&[modifiers], true, 5), (&[modifiers, F8], true, 8), (&[F8], true, 8)]);
        p.expect_true(n == 0, &format!("{name}+F8, {name} released first: does not switch"));
    }
    let n = press(&mut l, &[(&[CTRL], true, 5), (&[CTRL, F8], true, 8), (&[CTRL], true, 5)]);
    p.expect_true(n == 0, "Ctrl+F8, F8 released first: does not switch");
    let n = press(&mut l, &[(&[], false, 5), (&[F8], false, 8), (&[F8], true, 8)]);
    p.expect_true(n == 0, "F8 held while changing back to the game: does not switch");
    *KEYS.lock().unwrap() = vec![F8];
    std::thread::sleep(Duration::from_millis(600));
    let n = press(&mut l, &[(&[F8], true, 8)]);
    p.expect_true(n == 0, "the same if the game draws no frames in the background");
    p.expect_true(l.plugin != 0.0, "keeps steering through all of this");
    let n = press(&mut l, &[(&[F8], true, 60)]);
    p.expect_true(n == 1 && l.plugin == 0.0, "F8 alone switches off, only once even if held for long");
    let n = press(&mut l, &[(&[F8], true, 4), (&[], true, 60)]);
    p.expect_true(n == 1 && l.plugin != 0.0, "F8 once more switches on again");

    // Released steering wheel with force feedback, as recorded in the game with a Logitech G923: it stands beside
    // the centre and turns against the steering in bends. None of that is an intervention.
    let count = |what: &str| host(|w| w.messages.iter().filter(|m| m.contains(what)).count());
    let ended = || count("hands over") + count("switched off");
    relocate(&mut l, start);
    let previous = ended();
    for (force, rest) in [(1.2, 0.014), (1.4, -0.025), (0.6, 0.03)] {
        l.released = Some(Wheel { force, rest });
        let d = measure(&mut l, 30.0);
        p.expect_true(
            ended() == previous && l.plugin != 0.0 && d < 0.8,
            &format!("released wheel (force {force}, {rest} beside the centre): keeps steering for 30 s, largest deviation {d:.2} m"),
        );
    }
    // But a person who turns the wheel has to win, with and against the bend
    for direction in [1.0, -1.0] {
        l.released = None;
        relocate(&mut l, curve);
        l.released = Some(Wheel::G923);
        measure(&mut l, 2.0);
        l.released = None;
        let side = direction * l.plugin.signum();
        let (from, mut n) = (l.hand, 0);
        let steering = host(|w| w.messages.len());
        while n < 300 && !host(|w| w.messages[steering..].iter().any(|m| m.contains("you are steering"))) {
            l.hand += side * 0.15 * DT;
            l.frame();
            n += 1;
        }
        let way = (l.hand - from).abs();
        p.expect_true(
            n < 60 && way < 0.1,
            &format!("person steers {} the bend: hands over after {:.2} s and {way:.2} of the steering wheel", if direction > 0.0 { "with" } else { "against" }, n as f64 * DT),
        );
    }
    // Moving out of the lane, for example while the person is changing lanes
    l.released = None;
    l.hand = 0.0;
    let (pos, w) = net.bend(straight).point_at(0.5);
    let beside = Point { x: pos.x - w.cos() * 0.5, y: pos.y, z: pos.z + w.sin() * 0.5 };
    l.trip = Drive::new(Truck::normal(), beside, w + 0.04, 80.0 / 3.6);
    let previous = count("s  steering");
    (0..60).for_each(|_| l.frame());
    p.expect_true(count("s  steering") == previous, "truck leaving the lane: does not take over");

    // If the game really does not accept the steering, it has to notice and switch off in the end
    l.deaf = true;
    let previous = count("switched off: the game does not accept");
    let mut attempts = 0;
    while attempts < 8 && count("switched off: the game does not accept") == previous {
        relocate(&mut l, curve);
        attempts += 1;
    }
    p.expect_true((3..8).contains(&attempts), &format!("game ignores the steering: switches off after {attempts} attempts"));
    l.deaf = false;
    press(&mut l, &[(&[F8], true, 4)]);

    // Pause while steering
    relocate(&mut l, straight);
    p.expect_true(l.plugin != 0.0, "steers again before the pause");
    event(EVENT_PAUSED, std::ptr::null());
    p.expect_true(fetch_steering() == 0.0, "pause: steering at zero at once");

    unsafe {
        e_end();
        t_end();
        p.expect_true(t_init(TELEMETRY_1_01, &telemetry(c"eut2")) == OK, "can be restarted while the game is running");
        // The setting on_at_start switches on once, the key being held must not switch off again right away
        let n = press(&mut l, &[(&[F8], true, 8)]);
        p.expect_true(n == 1, "F8 already held at the start: does not switch");
        t_end();
        std::fs::write(work_dir.join("spurassistent.ini"), "key = Ctrl+F8\nvolume = 0\n").unwrap();
        t_init(TELEMETRY_1_01, &telemetry(c"eut2"));
        let alone = press(&mut l, &[(&[], true, 3), (&[F8], true, 8)]);
        let with_ctrl = press(&mut l, &[(&[CTRL], true, 3), (&[CTRL, F8], true, 8), (&[F8], true, 8)]);
        p.expect_true((alone, with_ctrl) == (0, 1), "Ctrl+F8 set as the own key: only switches with Ctrl");
        t_end();
        p.expect_true(FreeLibrary(module) != 0, "the DLL unloads cleanly");
    }
    let csv = std::fs::read_to_string(work_dir.join("spurassistent_trip.csv")).unwrap_or_default();
    p.expect_true(csv.lines().count() > 500, &format!("recording written, {} lines", csv.lines().count()));
    println!("\n{}", if p.0 == 0 { "All passed".into() } else { format!("{} failed", p.0) });
    std::process::exit(p.0.min(1) as i32);
}
