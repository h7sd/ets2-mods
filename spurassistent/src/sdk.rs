//! The parts of the official SCS SDK 1.17 that this plugin needs. Names and memory layout follow the C
//! header files of the SDK (64 bit).

use std::ffi::{c_char, c_void};

pub type ResultCode = i32;
pub const OK: ResultCode = 0;
pub const UNSUPPORTED: ResultCode = -1;
pub const NOT_FOUND: ResultCode = -4;
pub const GENERIC_ERROR: ResultCode = -7;

pub const NIL: u32 = u32::MAX;

pub const LOG_MESSAGE: i32 = 0;
pub const LOG_WARNING: i32 = 1;
pub const LOG_ERROR: i32 = 2;
pub type LogFn = unsafe extern "system" fn(kind: i32, text: *const c_char);

// ---------- Values ----------

pub const BOOL: u32 = 1;
pub const S32: u32 = 2;
pub const U32: u32 = 3;
pub const FLOAT: u32 = 5;
pub const FVECTOR: u32 = 7;
pub const DPLACEMENT: u32 = 11;
pub const STRING: u32 = 12;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DPlacement {
    pub pos: [f64; 3],
    /// Heading, pitch, roll in rotations
    pub position: [f32; 3],
    _fill: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union ValueContent {
    pub bool_: u8,
    pub s32: i32,
    pub u32_: u32,
    pub float: f32,
    pub fvector: [f32; 3],
    pub dplacement: DPlacement,
    pub text: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Value {
    pub kind: u32,
    _fill: u32,
    pub content: ValueContent,
}

impl Value {
    pub fn new(kind: u32, content: ValueContent) -> Self {
        Value { kind, _fill: 0, content }
    }
    pub fn placement(pos: [f64; 3], position: [f32; 3]) -> Self {
        Self::new(DPLACEMENT, ValueContent { dplacement: DPlacement { pos, position, _fill: 0 } })
    }
}

#[repr(C)]
pub struct NamedValue {
    pub name: *const c_char,
    pub index: u32,
    _fill: u32,
    pub value: Value,
}

impl NamedValue {
    pub fn new(name: *const c_char, index: u32, value: Value) -> Self {
        NamedValue { name, index, _fill: 0, value }
    }
}

// ---------- Telemetry ----------

pub const EVENT_FRAME_START: u32 = 1;
pub const EVENT_FRAME_END: u32 = 2;
pub const EVENT_PAUSED: u32 = 3;
pub const EVENT_STARTED: u32 = 4;
pub const EVENT_CONFIGURATION: u32 = 5;

pub type EventFn = unsafe extern "system" fn(event: u32, info: *const c_void, context: *mut c_void);
pub type ChannelFn = unsafe extern "system" fn(name: *const c_char, index: u32, value: *const Value, context: *mut c_void);

#[repr(C)]
pub struct FrameStart {
    pub flags: u32,
    _fill: u32,
    pub render_time: u64,
    pub simulation_time: u64,
    pub simulation_time_without_pause: u64,
}

impl FrameStart {
    pub fn new(microseconds: u64) -> Self {
        FrameStart {
            flags: 0,
            _fill: 0,
            render_time: microseconds,
            simulation_time: microseconds,
            simulation_time_without_pause: microseconds,
        }
    }
}

#[repr(C)]
pub struct Configuration {
    pub id: *const c_char,
    pub attributes: *const NamedValue,
}

#[repr(C)]
pub struct Common {
    pub game_name: *const c_char,
    pub game_id: *const c_char,
    pub game_version: u32,
    pub _fill: u32,
    pub log: Option<LogFn>,
}

pub const TELEMETRY_1_00: u32 = 0x0001_0000;
pub const TELEMETRY_1_01: u32 = 0x0001_0001;

#[repr(C)]
pub struct TelemetryInit {
    pub common: Common,
    pub event_on: unsafe extern "system" fn(u32, EventFn, *mut c_void) -> ResultCode,
    pub event_off: unsafe extern "system" fn(u32) -> ResultCode,
    pub channel_on: unsafe extern "system" fn(*const c_char, u32, u32, u32, ChannelFn, *mut c_void) -> ResultCode,
    pub channel_off: unsafe extern "system" fn(*const c_char, u32, u32) -> ResultCode,
}

// ---------- Input ----------

pub const INPUT_1_00: u32 = 0x0001_0000;
/// Inputs of such a device act directly on the game function of the same name, without any key binding
pub const DEVICE_SEMANTICAL: u32 = 2;
pub const FIRST_IN_FRAME: u32 = 1;

#[repr(C)]
pub struct InputValue {
    pub name: *const c_char,
    pub display_name: *const c_char,
    pub kind: u32,
    pub _fill: u32,
}

#[repr(C)]
pub union InputContent {
    pub bool_: u8,
    pub float: f32,
    pub _size: [f32; 6],
}

#[repr(C)]
pub struct InputEvent {
    pub input_value: u32,
    pub content: InputContent,
}

#[repr(C)]
pub struct Device {
    pub name: *const c_char,
    pub display_name: *const c_char,
    pub kind: u32,
    pub count: u32,
    pub inputs: *const InputValue,
    pub context: *mut c_void,
    pub active: Option<unsafe extern "system" fn(active: u8, context: *mut c_void)>,
    pub event: unsafe extern "system" fn(out: *mut InputEvent, flags: u32, context: *mut c_void) -> ResultCode,
}

#[repr(C)]
pub struct InputInit {
    pub common: Common,
    pub device_on: unsafe extern "system" fn(*const Device) -> ResultCode,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// Sizes and offsets from the header files of the SDK. If they are wrong, the game crashes.
    #[test]
    fn memory_layout_as_in_the_sdk() {
        assert_eq!(size_of::<DPlacement>(), 40);
        assert_eq!((size_of::<Value>(), offset_of!(Value, content)), (48, 8));
        assert_eq!((size_of::<NamedValue>(), offset_of!(NamedValue, value)), (64, 16));
        assert_eq!(size_of::<FrameStart>(), 32);
        assert_eq!((size_of::<Common>(), offset_of!(Common, log)), (32, 24));
        assert_eq!((offset_of!(TelemetryInit, event_on), offset_of!(TelemetryInit, channel_on)), (32, 48));
        assert_eq!(size_of::<TelemetryInit>(), 64);
        assert_eq!(size_of::<InputValue>(), 24);
        assert_eq!((size_of::<InputEvent>(), offset_of!(InputEvent, content)), (28, 4));
        assert_eq!((size_of::<Device>(), offset_of!(Device, event)), (56, 48));
        assert_eq!(size_of::<InputInit>(), 40);
    }
}
