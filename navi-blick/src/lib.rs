//! Navi-Blick: one key moves the camera in Euro Truck Simulator 2 to the sat nav display and back.
//!
//! The plugin only uses the official interface of the game (SCS SDK). It reads from the telemetry where the
//! driver is looking and turns the camera as an additional input device.

pub mod config;
pub mod pilot;
pub mod sdk;
pub mod windows;

use std::ffi::{c_char, c_void, CStr, CString};
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use config::Config;
use pilot::{Outcome, Output, Pilot, View};
use windows::{Button, Combo, Sound};

/// This is roughly where the sat nav is in most trucks. Applies until an own view is saved.
const USUAL_DISPLAY: View = View { yaw: -33.0, pitch: -20.0 };
const GAME_FOLDER: &str = "Euro Truck Simulator 2";

/// Order as in `INPUTS`.
const ROTATE: u32 = 0;
const LEFT_RIGHT: u32 = 1;
const UP_DOWN: u32 = 2;
const ZOOM: u32 = 3;
const INPUTS: [(&CStr, &CStr, u32); 4] = [
    (c"camrotate", c"Look around", sdk::TYPE_BOOL),
    (c"camlr", c"Look left right", sdk::TYPE_FLOAT),
    (c"camud", c"Look up down", sdk::TYPE_FLOAT),
    (c"camzoom", c"Zoom", sdk::TYPE_BOOL),
];

static PLUGIN: Mutex<Option<Plugin>> = Mutex::new(None);
static LOG: Mutex<Option<sdk::LogFn>> = Mutex::new(None);

/// Settings including the file they come from.
struct Store {
    path: Option<PathBuf>,
    changed: Option<SystemTime>,
    next_look: Instant,
    config: Config,
    toggle_key: Option<Combo>,
    save_key: Option<Combo>,
}

struct Plugin {
    store: Store,
    pilot: Pilot,
    truck: String,
    /// Direction of view as the game reports it.
    head: Option<(f64, f64)>,
    paused: bool,
    /// The game's clock in microseconds and an own one as a fallback.
    render_time: Option<u64>,
    frame_length: Option<f64>,
    last_frame: Option<Instant>,
    toggle_button: Button,
    save_button: Button,
    output: Output,
    /// What the game got last. `None`: send everything again.
    sent: [Option<u32>; 4],
    /// Messages for the game log. They are only written once nothing is locked any more.
    messages: Vec<(i32, String)>,
}

impl Store {
    fn open() -> Self {
        let beside = windows::own_folder().map(|d| d.join(config::FILE_NAME)).filter(|p| p.is_file());
        let usual = || Some(windows::documents()?.join(GAME_FOLDER)).filter(|d| d.is_dir());
        Store {
            path: beside.or_else(|| usual().map(|d| d.join(config::FILE_NAME))),
            changed: None,
            next_look: Instant::now(),
            config: Config::parse(""),
            toggle_key: None,
            save_key: None,
        }
    }

    fn read(&self) -> Option<(String, Option<SystemTime>)> {
        let path = self.path.as_ref()?;
        let changed = fs::metadata(path).ok()?.modified().ok();
        Some((config::decode(&fs::read(path).ok()?), changed))
    }

    /// Reads the file again if it has changed. If it is missing at the start, it is created.
    fn load(&mut self, first: bool, messages: &mut Vec<(i32, String)>) {
        self.next_look = Instant::now() + Duration::from_secs(1);
        if first {
            if let Some(path) = self.path.as_ref().filter(|p| !p.exists()) {
                if let Err(e) = fs::write(path, config::DEFAULT_TEXT.replace('\n', "\r\n")) {
                    messages.push((sdk::LOG_WARNING, format!("cannot create {}: {e}", config::FILE_NAME)));
                }
            }
        } else {
            let now = self.path.as_ref().and_then(|p| fs::metadata(p).ok()?.modified().ok());
            if now.is_none() || now == self.changed {
                return;
            }
        }
        match self.read() {
            Some((text, changed)) => {
                self.changed = changed;
                self.apply(Config::parse(&text), messages);
            }
            None if first => self.apply(Config::parse(""), messages),
            None => {}
        }
    }

    fn apply(&mut self, config: Config, messages: &mut Vec<(i32, String)>) {
        let mut warn = |text: String| messages.push((sdk::LOG_WARNING, text));
        let mut key = |text: &str, usual: &str| {
            Combo::parse(text)
                .map_err(|e| warn(format!("{e}. Using {usual} instead.")))
                .or_else(|()| Combo::parse(usual))
                .ok()
        };
        self.toggle_key = key(&config.toggle_key, "P");
        self.save_key = key(&config.save_key, "Alt+P");
        if self.save_key == self.toggle_key {
            warn("“key” and “save” are the same. Saving is therefore off.".into());
            self.save_key = None;
        }
        for problem in &config.problems {
            warn(problem.clone());
        }
        messages.push((
            sdk::LOG_MESSAGE,
            format!("key {}, save the view with {}", config.toggle_key, config.save_key),
        ));
        self.config = config;
    }

    fn save_view(&mut self, truck: &str, view: View, messages: &mut Vec<(i32, String)>) -> Result<(), String> {
        let path = self.path.clone().ok_or("the folder of the game in “Documents” is missing")?;
        // If the file exists but cannot be read, it must not be overwritten.
        let text = match fs::read(&path) {
            Ok(bytes) => config::decode(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => config::DEFAULT_TEXT.replace('\n', "\r\n"),
            Err(e) => return Err(e.to_string()),
        };
        let text = config::with_view(&text, truck, view);
        let new = path.with_extension("ini.new");
        fs::write(&new, &text).and_then(|()| fs::rename(&new, &path)).map_err(|e| e.to_string())?;
        self.changed = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        self.apply(Config::parse(&text), messages);
        Ok(())
    }
}

impl Plugin {
    fn new() -> Self {
        let mut messages = vec![];
        let mut store = Store::open();
        store.load(true, &mut messages);
        Plugin {
            store,
            pilot: Pilot::default(),
            truck: "truck".into(),
            head: None,
            // The game starts paused and reports when it gets going.
            paused: true,
            render_time: None,
            frame_length: None,
            last_frame: None,
            toggle_button: Button::default(),
            save_button: Button::default(),
            output: Output::default(),
            sent: [None; 4],
            messages,
        }
    }

    fn note(&mut self, text: impl Into<String>) {
        self.messages.push((sdk::LOG_MESSAGE, text.into()));
    }

    fn set_truck(&mut self, id: &str) {
        let truck = config::truck_key(id);
        if truck != self.truck {
            self.truck = truck;
            self.pilot.reset();
            self.output = Output::default();
        }
    }

    fn frame_start(&mut self, info: &sdk::FrameStart) {
        let restarted = info.flags & sdk::FRAME_TIMER_RESTART != 0;
        self.frame_length = self
            .render_time
            .filter(|last| !restarted && info.render_time > *last)
            .map(|last| (info.render_time - last) as f64 / 1e6);
        self.render_time = Some(info.render_time);
    }

    /// A frame is finished: check the keys and work out what should happen in the next one.
    fn frame_end(&mut self) {
        let now = Instant::now();
        let own_length = self.last_frame.replace(now).map(|last| (now - last).as_secs_f64());
        let dt = self.frame_length.take().or(own_length).unwrap_or(1.0 / 60.0);
        if now >= self.store.next_look && !self.pilot.is_moving() {
            self.store.load(false, &mut self.messages);
        }

        let front = windows::game_in_front();
        let save_pressed = self.save_button.pressed(self.store.save_key) && front;
        let toggle_pressed = self.toggle_button.pressed(self.store.toggle_key) && front;

        if self.paused {
            self.output = Output::default();
            return;
        }
        let settings = self.store.config.settings;
        let (output, outcome) = self.pilot.step(dt, self.head, settings);
        self.output = output;
        if outcome == Some(Outcome::NoResponse) {
            self.note("The camera does not move. This only works in the interior view.");
        }

        if save_pressed {
            self.save();
        } else if toggle_pressed {
            let view = self.store.config.view(&self.truck);
            if view.is_none() && !self.pilot.at_display() && !self.pilot.is_moving() {
                let key = self.store.config.save_key.clone();
                self.note(format!("No view saved for {} yet ({key}).", self.truck));
            }
            if !self.pilot.toggle(view.unwrap_or(USUAL_DISPLAY), settings) {
                self.note("The game is not reporting a direction of view right now.");
            }
        }
    }

    fn save(&mut self) {
        let Some(view) = self.pilot.view().filter(|_| !self.pilot.is_moving()) else {
            windows::play(Sound::Failed);
            return;
        };
        match self.store.save_view(&self.truck, view, &mut self.messages) {
            Ok(()) => {
                self.pilot.park();
                self.note(format!("View for {} saved.", self.truck));
                windows::play(Sound::Saved);
            }
            Err(e) => {
                self.messages.push((sdk::LOG_WARNING, format!("View not saved: {e}")));
                windows::play(Sound::Failed);
            }
        }
    }

    /// Next change for the game, or `None` if it knows everything.
    fn next_input(&mut self, flags: u32) -> Option<sdk::InputEvent> {
        if flags & sdk::INPUT_AFTER_ACTIVATION != 0 {
            self.sent = [None; 4];
        }
        // If no more frames arrive, no old value may remain: it would keep turning forever.
        if self.last_frame.is_none_or(|last| last.elapsed() > Duration::from_millis(300)) {
            self.output = Output::default();
        }
        let o = self.output;
        let mut wanted = [0; 4];
        wanted[ROTATE as usize] = o.rotate as u32;
        wanted[LEFT_RIGHT as usize] = o.left_right.to_bits();
        wanted[UP_DOWN as usize] = o.up_down.to_bits();
        wanted[ZOOM as usize] = o.zoom as u32;
        let index = (0..4).find(|i| self.sent[*i] != Some(wanted[*i]))?;
        self.sent[index] = Some(wanted[index]);
        let mut event = sdk::InputEvent { index: index as u32, ..sdk::InputEvent::EMPTY };
        if INPUTS[index].2 == sdk::TYPE_BOOL {
            event.data.flag = wanted[index] as u8;
        } else {
            event.data.float = f32::from_bits(wanted[index]);
        }
        Some(event)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}

fn log(kind: i32, text: &str) {
    let Some(write) = *lock(&LOG) else { return };
    if let Ok(line) = CString::new(format!("[navi-blick] {text}")) {
        unsafe { write(kind, line.as_ptr()) };
    }
}

/// Runs something with the plugin and writes its messages afterwards. An error in it only turns off the
/// plugin, the game keeps running.
fn with_plugin<T>(work: impl FnOnce(&mut Plugin) -> T) -> Option<T> {
    let run = || {
        let mut guard = lock(&PLUGIN);
        let plugin = guard.as_mut()?;
        let result = work(plugin);
        Some((result, std::mem::take(&mut plugin.messages)))
    };
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Some((result, messages))) => {
            for (kind, text) in messages {
                log(kind, &text);
            }
            Some(result)
        }
        Ok(None) => None,
        Err(_) => {
            *lock(&PLUGIN) = None;
            log(sdk::LOG_WARNING, "Unexpected error, the plugin is off until the next start.");
            None
        }
    }
}

/// Is this our game? Then also remembers where messages go.
unsafe fn accept_game(common: &sdk::CommonParams) -> bool {
    *lock(&LOG) = Some(common.log);
    let ets2 = !common.game_id.is_null() && CStr::from_ptr(common.game_id) == c"eut2";
    if !ets2 {
        log(sdk::LOG_WARNING, "This plugin is only for Euro Truck Simulator 2.");
    }
    ets2
}

/// # Safety
/// Called by the game with valid pointers.
#[no_mangle]
pub unsafe extern "system" fn scs_telemetry_init(version: u32, params: *const sdk::TelemetryParams) -> i32 {
    if version != sdk::TELEMETRY_1_00 && version != sdk::TELEMETRY_1_01 {
        return sdk::UNSUPPORTED;
    }
    let Some(params) = params.as_ref() else { return sdk::INVALID_PARAMETER };
    if !accept_game(&params.common) {
        return sdk::UNSUPPORTED;
    }
    let Ok(plugin) = catch_unwind(Plugin::new) else { return sdk::GENERIC_ERROR };
    *lock(&PLUGIN) = Some(plugin);

    let events = [
        sdk::EVENT_FRAME_START,
        sdk::EVENT_FRAME_END,
        sdk::EVENT_PAUSED,
        sdk::EVENT_STARTED,
        sdk::EVENT_CONFIGURATION,
    ];
    let ok = events.iter().all(|e| (params.register_for_event)(*e, on_event, null_mut()) == sdk::OK)
        && (params.register_for_channel)(
            c"truck.head.offset".as_ptr(),
            sdk::NIL,
            sdk::TYPE_FPLACEMENT,
            sdk::CHANNEL_EACH_FRAME | sdk::CHANNEL_NO_VALUE,
            on_head,
            null_mut(),
        ) == sdk::OK;
    if !ok {
        *lock(&PLUGIN) = None;
        log(sdk::LOG_WARNING, "The game does not provide the direction of view, the plugin stays off.");
        return sdk::GENERIC_ERROR;
    }
    with_plugin(|p| p.note(concat!("Version ", env!("CARGO_PKG_VERSION"), " ready")));
    sdk::OK
}

#[no_mangle]
pub extern "system" fn scs_telemetry_shutdown() {
    *lock(&PLUGIN) = None;
}

/// # Safety
/// Called by the game with valid pointers.
#[no_mangle]
pub unsafe extern "system" fn scs_input_init(version: u32, params: *const sdk::InputParams) -> i32 {
    if version != sdk::INPUT_1_00 {
        return sdk::UNSUPPORTED;
    }
    let Some(params) = params.as_ref() else { return sdk::INVALID_PARAMETER };
    if !accept_game(&params.common) {
        return sdk::UNSUPPORTED;
    }
    let inputs = INPUTS.map(|(name, display_name, value_type)| sdk::InputDeviceInput {
        name: name.as_ptr(),
        display_name: display_name.as_ptr(),
        value_type,
        _padding: 0,
    });
    let device = sdk::InputDevice {
        name: c"navi_blick".as_ptr(),
        display_name: c"Navi Blick".as_ptr(),
        kind: sdk::DEVICE_SEMANTICAL,
        input_count: inputs.len() as u32,
        inputs: inputs.as_ptr(),
        context: null_mut(),
        active: None,
        event: on_input,
    };
    let result = (params.register_device)(&device);
    if result != sdk::OK {
        log(sdk::LOG_WARNING, &format!("The game does not accept the camera control (error {result})."));
        return sdk::GENERIC_ERROR;
    }
    sdk::OK
}

#[no_mangle]
pub extern "system" fn scs_input_shutdown() {
    *lock(&LOG) = None;
}

unsafe extern "system" fn on_event(event: u32, info: *const c_void, _: sdk::Context) {
    with_plugin(|p| match event {
        sdk::EVENT_FRAME_START => {
            if let Some(info) = info.cast::<sdk::FrameStart>().as_ref() {
                p.frame_start(info);
            }
        }
        sdk::EVENT_FRAME_END => p.frame_end(),
        sdk::EVENT_PAUSED => {
            p.paused = true;
            p.output = Output::default();
        }
        sdk::EVENT_STARTED => p.paused = false,
        sdk::EVENT_CONFIGURATION => {
            if let Some(id) = info.cast::<sdk::Configuration>().as_ref().and_then(|c| truck_id(c)) {
                p.set_truck(&id);
            }
        }
        _ => {}
    });
}

/// Identifier of the truck if the message is about the truck. Without a truck there is none.
unsafe fn truck_id(info: &sdk::Configuration) -> Option<String> {
    if info.id.is_null() || CStr::from_ptr(info.id) != c"truck" || info.attributes.is_null() {
        return None;
    }
    let mut attribute = info.attributes;
    while !(*attribute).name.is_null() {
        let a = &*attribute;
        if CStr::from_ptr(a.name) == c"id" && a.value.kind == sdk::TYPE_STRING && !a.value.data.string.is_null() {
            return Some(CStr::from_ptr(a.value.data.string).to_string_lossy().into_owned());
        }
        attribute = attribute.add(1);
    }
    None
}

unsafe extern "system" fn on_head(_: *const c_char, _: u32, value: *const sdk::Value, _: sdk::Context) {
    let head = value.as_ref().filter(|v| v.kind == sdk::TYPE_FPLACEMENT).map(|v| {
        let p = v.data.placement;
        (p.heading as f64, p.pitch as f64)
    });
    with_plugin(|p| p.head = head.filter(|h| h.0.is_finite() && h.1.is_finite()));
}

unsafe extern "system" fn on_input(event: *mut sdk::InputEvent, flags: u32, _: sdk::Context) -> i32 {
    match with_plugin(|p| p.next_input(flags)).flatten() {
        Some(e) if !event.is_null() => {
            *event = e;
            sdk::OK
        }
        _ => sdk::NOT_FOUND,
    }
}
