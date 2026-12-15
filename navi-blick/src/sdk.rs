//! The parts of the official SCS SDK that the plugin needs (version 1.14, MIT licence).

use std::ffi::{c_char, c_void};

pub type Context = *mut c_void;

pub const OK: i32 = 0;
pub const UNSUPPORTED: i32 = -1;
pub const INVALID_PARAMETER: i32 = -2;
pub const NOT_FOUND: i32 = -4;
pub const GENERIC_ERROR: i32 = -7;

pub const NIL: u32 = u32::MAX;

pub const LOG_MESSAGE: i32 = 0;
pub const LOG_WARNING: i32 = 1;

pub const TELEMETRY_1_00: u32 = 0x1_0000;
pub const TELEMETRY_1_01: u32 = 0x1_0001;
pub const INPUT_1_00: u32 = 0x1_0000;

pub const EVENT_FRAME_START: u32 = 1;
pub const EVENT_FRAME_END: u32 = 2;
pub const EVENT_PAUSED: u32 = 3;
pub const EVENT_STARTED: u32 = 4;
pub const EVENT_CONFIGURATION: u32 = 5;

/// The game's clocks were reset.
pub const FRAME_TIMER_RESTART: u32 = 1;
/// The input has just become active again, the game no longer knows any old values.
pub const INPUT_AFTER_ACTIVATION: u32 = 2;

/// Also report if the value has not changed / if there is none right now.
pub const CHANNEL_EACH_FRAME: u32 = 1;
pub const CHANNEL_NO_VALUE: u32 = 2;

pub const TYPE_BOOL: u32 = 1;
pub const TYPE_FLOAT: u32 = 5;
pub const TYPE_FPLACEMENT: u32 = 10;
pub const TYPE_STRING: u32 = 12;

/// Inputs of this device type go directly to the game controls of the same name.
pub const DEVICE_SEMANTICAL: u32 = 2;

pub type LogFn = unsafe extern "system" fn(i32, *const c_char);
pub type EventFn = unsafe extern "system" fn(u32, *const c_void, Context);
pub type ChannelFn = unsafe extern "system" fn(*const c_char, u32, *const Value, Context);
pub type ActiveFn = unsafe extern "system" fn(u8, Context);
pub type InputEventFn = unsafe extern "system" fn(*mut InputEvent, u32, Context) -> i32;

pub type RegisterEventFn = unsafe extern "system" fn(u32, EventFn, Context) -> i32;
pub type UnregisterEventFn = unsafe extern "system" fn(u32) -> i32;
pub type RegisterChannelFn =
    unsafe extern "system" fn(*const c_char, u32, u32, u32, ChannelFn, Context) -> i32;
pub type UnregisterChannelFn = unsafe extern "system" fn(*const c_char, u32, u32) -> i32;
pub type RegisterDeviceFn = unsafe extern "system" fn(*const InputDevice) -> i32;

#[repr(C)]
pub struct CommonParams {
    pub game_name: *const c_char,
    pub game_id: *const c_char,
    pub game_version: u32,
    pub _padding: u32,
    pub log: LogFn,
}

#[repr(C)]
pub struct TelemetryParams {
    pub common: CommonParams,
    pub register_for_event: RegisterEventFn,
    pub unregister_from_event: UnregisterEventFn,
    pub register_for_channel: RegisterChannelFn,
    pub unregister_from_channel: UnregisterChannelFn,
}

#[repr(C)]
pub struct InputParams {
    pub common: CommonParams,
    pub register_device: RegisterDeviceFn,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Placement {
    pub position: [f32; 3],
    /// 0 to 1 corresponds to 0 to 360 degrees, counted to the left.
    pub heading: f32,
    /// 0.25 is straight up.
    pub pitch: f32,
    pub roll: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union ValueData {
    pub placement: Placement,
    pub string: *const c_char,
    _size: [u64; 5],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Value {
    pub kind: u32,
    pub _padding: u32,
    pub data: ValueData,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NamedValue {
    pub name: *const c_char,
    pub index: u32,
    pub _padding: u32,
    pub value: Value,
}

/// Times in microseconds.
#[repr(C)]
pub struct FrameStart {
    pub flags: u32,
    pub _padding: u32,
    pub render_time: u64,
    pub simulation_time: u64,
    pub paused_simulation_time: u64,
}

#[repr(C)]
pub struct Configuration {
    pub id: *const c_char,
    /// Ends with an entry without a name.
    pub attributes: *const NamedValue,
}

#[repr(C)]
pub struct InputDeviceInput {
    pub name: *const c_char,
    pub display_name: *const c_char,
    pub value_type: u32,
    pub _padding: u32,
}

#[repr(C)]
pub struct InputDevice {
    pub name: *const c_char,
    pub display_name: *const c_char,
    pub kind: u32,
    pub input_count: u32,
    pub inputs: *const InputDeviceInput,
    pub context: Context,
    pub active: Option<ActiveFn>,
    pub event: InputEventFn,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union InputEventData {
    pub flag: u8,
    pub float: f32,
    _size: [f32; 6],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct InputEvent {
    pub index: u32,
    pub data: InputEventData,
}

impl InputEvent {
    pub const EMPTY: InputEvent = InputEvent { index: 0, data: InputEventData { _size: [0.0; 6] } };
}

// The sizes are the ones from the SDK. If one is wrong, the plugin does not even build.
const _: () = {
    assert!(size_of::<CommonParams>() == 32);
    assert!(size_of::<TelemetryParams>() == 64);
    assert!(size_of::<InputParams>() == 40);
    assert!(size_of::<Placement>() == 24);
    assert!(size_of::<Value>() == 48);
    assert!(size_of::<NamedValue>() == 64);
    assert!(size_of::<FrameStart>() == 32);
    assert!(size_of::<Configuration>() == 16);
    assert!(size_of::<InputDeviceInput>() == 24);
    assert!(size_of::<InputDevice>() == 56);
    assert!(size_of::<InputEvent>() == 28);
};
