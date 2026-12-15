//! Die Teile des offiziellen SCS SDK 1.17, die dieses Plugin braucht.
//! Namen und Speicherbild folgen den C-Kopfdateien des SDK (64 Bit).

use std::ffi::{c_char, c_void};

pub type Ergebnis = i32;
pub const OK: Ergebnis = 0;
pub const UNSUPPORTED: Ergebnis = -1;
pub const NOT_FOUND: Ergebnis = -4;
pub const GENERIC_ERROR: Ergebnis = -7;

pub const NIL: u32 = u32::MAX;

pub const LOG_MESSAGE: i32 = 0;
pub const LOG_WARNING: i32 = 1;
pub const LOG_ERROR: i32 = 2;
pub type LogFn = unsafe extern "system" fn(art: i32, text: *const c_char);

// ---------- Werte ----------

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
    pub ort: [f64; 3],
    /// Richtung, Neigung, Rollen in Umdrehungen
    pub lage: [f32; 3],
    _fuell: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union WertInhalt {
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
pub struct Wert {
    pub art: u32,
    _fuell: u32,
    pub inhalt: WertInhalt,
}

impl Wert {
    pub fn neu(art: u32, inhalt: WertInhalt) -> Self {
        Wert { art, _fuell: 0, inhalt }
    }
    pub fn placement(ort: [f64; 3], lage: [f32; 3]) -> Self {
        Self::neu(DPLACEMENT, WertInhalt { dplacement: DPlacement { ort, lage, _fuell: 0 } })
    }
}

#[repr(C)]
pub struct BenannterWert {
    pub name: *const c_char,
    pub index: u32,
    _fuell: u32,
    pub wert: Wert,
}

impl BenannterWert {
    pub fn neu(name: *const c_char, index: u32, wert: Wert) -> Self {
        BenannterWert { name, index, _fuell: 0, wert }
    }
}

// ---------- Telemetrie ----------

pub const EREIGNIS_FRAME_START: u32 = 1;
pub const EREIGNIS_FRAME_END: u32 = 2;
pub const EREIGNIS_PAUSE: u32 = 3;
pub const EREIGNIS_WEITER: u32 = 4;
pub const EREIGNIS_KONFIGURATION: u32 = 5;

pub type EreignisFn = unsafe extern "system" fn(ereignis: u32, info: *const c_void, kontext: *mut c_void);
pub type KanalFn = unsafe extern "system" fn(name: *const c_char, index: u32, wert: *const Wert, kontext: *mut c_void);

#[repr(C)]
pub struct FrameStart {
    pub merker: u32,
    _fuell: u32,
    pub render_zeit: u64,
    pub simulations_zeit: u64,
    pub simulations_zeit_ohne_pause: u64,
}

impl FrameStart {
    pub fn neu(mikrosekunden: u64) -> Self {
        FrameStart {
            merker: 0,
            _fuell: 0,
            render_zeit: mikrosekunden,
            simulations_zeit: mikrosekunden,
            simulations_zeit_ohne_pause: mikrosekunden,
        }
    }
}

#[repr(C)]
pub struct Konfiguration {
    pub id: *const c_char,
    pub merkmale: *const BenannterWert,
}

#[repr(C)]
pub struct Gemeinsam {
    pub spiel_name: *const c_char,
    pub spiel_id: *const c_char,
    pub spiel_version: u32,
    pub _fuell: u32,
    pub log: Option<LogFn>,
}

pub const TELEMETRIE_1_00: u32 = 0x0001_0000;
pub const TELEMETRIE_1_01: u32 = 0x0001_0001;

#[repr(C)]
pub struct TelemetrieStart {
    pub gemeinsam: Gemeinsam,
    pub ereignis_an: unsafe extern "system" fn(u32, EreignisFn, *mut c_void) -> Ergebnis,
    pub ereignis_ab: unsafe extern "system" fn(u32) -> Ergebnis,
    pub kanal_an: unsafe extern "system" fn(*const c_char, u32, u32, u32, KanalFn, *mut c_void) -> Ergebnis,
    pub kanal_ab: unsafe extern "system" fn(*const c_char, u32, u32) -> Ergebnis,
}

// ---------- Eingabe ----------

pub const EINGABE_1_00: u32 = 0x0001_0000;
/// Eingänge eines solchen Geräts wirken ohne Tastenbelegung direkt auf die gleichnamige Spielfunktion
pub const GERAET_SEMANTISCH: u32 = 2;
pub const ERSTER_IM_BILD: u32 = 1;

#[repr(C)]
pub struct Eingang {
    pub name: *const c_char,
    pub anzeige: *const c_char,
    pub art: u32,
    pub _fuell: u32,
}

#[repr(C)]
pub union EingabeInhalt {
    pub bool_: u8,
    pub float: f32,
    pub _groesse: [f32; 6],
}

#[repr(C)]
pub struct EingabeEreignis {
    pub eingang: u32,
    pub inhalt: EingabeInhalt,
}

#[repr(C)]
pub struct Geraet {
    pub name: *const c_char,
    pub anzeige: *const c_char,
    pub art: u32,
    pub anzahl: u32,
    pub eingaenge: *const Eingang,
    pub kontext: *mut c_void,
    pub aktiv: Option<unsafe extern "system" fn(aktiv: u8, kontext: *mut c_void)>,
    pub ereignis: unsafe extern "system" fn(aus: *mut EingabeEreignis, merker: u32, kontext: *mut c_void) -> Ergebnis,
}

#[repr(C)]
pub struct EingabeStart {
    pub gemeinsam: Gemeinsam,
    pub geraet_an: unsafe extern "system" fn(*const Geraet) -> Ergebnis,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// Größen und Abstände aus den Kopfdateien des SDK. Stimmen sie nicht, stürzt das Spiel ab.
    #[test]
    fn speicherbild_wie_im_sdk() {
        assert_eq!(size_of::<DPlacement>(), 40);
        assert_eq!((size_of::<Wert>(), offset_of!(Wert, inhalt)), (48, 8));
        assert_eq!((size_of::<BenannterWert>(), offset_of!(BenannterWert, wert)), (64, 16));
        assert_eq!(size_of::<FrameStart>(), 32);
        assert_eq!((size_of::<Gemeinsam>(), offset_of!(Gemeinsam, log)), (32, 24));
        assert_eq!((offset_of!(TelemetrieStart, ereignis_an), offset_of!(TelemetrieStart, kanal_an)), (32, 48));
        assert_eq!(size_of::<TelemetrieStart>(), 64);
        assert_eq!(size_of::<Eingang>(), 24);
        assert_eq!((size_of::<EingabeEreignis>(), offset_of!(EingabeEreignis, inhalt)), (28, 4));
        assert_eq!((size_of::<Geraet>(), offset_of!(Geraet, ereignis)), (56, 48));
        assert_eq!(size_of::<EingabeStart>(), 40);
    }
}
