//! Button prompts that follow the device in use (Transplantation feat-nr-nightfarers-to-er build.md B88, user 2026-12-06:
//! "the Revenant summon prompts always show Xbox buttons; show the keys of the device in use").
//!
//! - Device in use: the last input wins. Keyboard/mouse activity is a newly pressed key or mouse button seen by our own
//!   per-frame GetAsyncKeyState poll (gamepad virtual keys excluded); pad activity is an XInput state change past a dead
//!   zone (buttons, triggers > 30, sticks > 8000). The first version used GetLastInputInfo, which pad input also
//!   refreshes on the tester's machine: the prompt flashed the pad glyph and fell back to keys (build.md B88).
//! - Pad family: a Sony HID (vendor 0x054C) among the raw-input devices -> PlayStation glyphs (ER shows them for
//!   DualShock/DualSense), else Xbox. Re-checked every 5 s.
//! - Keyboard/mouse: the key the game itself has bound to the action (key_conflict::read_game_key_config): the keyboard
//!   key when one is bound, else the mouse button, each with its modifier.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::key_conflict::KeyConfigEntry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudDevice {
    Xbox,
    PlayStation,
    KeyboardMouse,
}

const PAD_TRIGGER_THRESHOLD: u8 = 30;
const PAD_STICK_THRESHOLD: i32 = 8000;
const SONY_VENDOR_ID: u32 = 0x054C;
const PAD_FAMILY_RECHECK_MS: u64 = 5000;

/// GetTickCount (ms) of the last significant pad input, 0 = none yet.
static LAST_PAD_TICK: AtomicU32 = AtomicU32::new(0);
/// GetTickCount (ms) of the last newly pressed key or mouse button, 0 = none yet.
static LAST_KB_TICK: AtomicU32 = AtomicU32::new(0);
static KB_DOWN: Mutex<[u64; 4]> = Mutex::new([0; 4]);
static LAST_PAD_STATE: Mutex<Option<(u16, bool, bool, [bool; 4])>> = Mutex::new(None);
/// 0 unknown, 1 Xbox, 2 PlayStation; and the GetTickCount64 of the check.
static PAD_FAMILY: AtomicU32 = AtomicU32::new(0);
static PAD_FAMILY_CHECKED: AtomicU64 = AtomicU64::new(0);

#[repr(C)]
#[derive(Clone, Copy)]
struct RawInputDeviceList {
    device: *mut core::ffi::c_void,
    kind: u32,
}

#[repr(C)]
struct RidDeviceInfo {
    size: u32,
    kind: u32,
    // RID_DEVICE_INFO_HID (the largest union member is 24 bytes)
    vendor_id: u32,
    product_id: u32,
    version: u32,
    usage_page_usage: u32,
    _pad: [u32; 2],
}

const RIM_TYPEHID: u32 = 2;
const RIDI_DEVICEINFO: u32 = 0x2000_000b;

#[link(name = "user32")]
unsafe extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetRawInputDeviceList(list: *mut RawInputDeviceList, count: *mut u32, size: u32) -> u32;
    fn GetRawInputDeviceInfoW(device: *mut core::ffi::c_void, command: u32, data: *mut core::ffi::c_void, size: *mut u32) -> u32;
    fn GetKeyNameTextW(lparam: i32, buffer: *mut u16, size: i32) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount() -> u32;
    fn GetTickCount64() -> u64;
}

/// Pad snapshot from nightfarer_input: buttons, trigger past threshold (L, R), sticks past threshold.
pub fn note_pad(buttons: u16, left_trigger: u8, right_trigger: u8, thumbs: [i16; 4]) {
    let snap = (
        buttons,
        left_trigger > PAD_TRIGGER_THRESHOLD,
        right_trigger > PAD_TRIGGER_THRESHOLD,
        thumbs.map(|t| (t as i32).abs() > PAD_STICK_THRESHOLD),
    );
    let Ok(mut last) = LAST_PAD_STATE.lock() else { return };
    let active = snap.0 != 0 || snap.1 || snap.2 || snap.3.iter().any(|&b| b);
    if active && *last != Some(snap) {
        LAST_PAD_TICK.store(unsafe { GetTickCount() }.max(1), Ordering::Relaxed);
    }
    *last = Some(snap);
}

/// Virtual keys polled for keyboard/mouse activity: mouse buttons and keys, without the gamepad keys (0xC3-0xDA) and
/// the generic Shift/Ctrl/Alt duplicates of the left/right keys.
fn polled_key(vk: i32) -> bool {
    !matches!(vk, 0x00 | 0x10..=0x12 | 0x07 | 0x0A..=0x0B | 0xC3..=0xDA | 0xE7 | 0xFF)
}

/// Each frame while the game has focus: records keyboard/mouse activity when a key or mouse button goes down.
pub fn note_keyboard_mouse() {
    let mut now = [0u64; 4];
    for vk in 1..0xFF {
        if polled_key(vk) && unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0 {
            now[(vk / 64) as usize] |= 1 << (vk % 64);
        }
    }
    let Ok(mut last) = KB_DOWN.lock() else { return };
    if (0..4).any(|i| now[i] & !last[i] != 0) {
        LAST_KB_TICK.store(unsafe { GetTickCount() }.max(1), Ordering::Relaxed);
    }
    *last = now;
}

fn pad_family() -> HudDevice {
    let now = unsafe { GetTickCount64() };
    let checked = PAD_FAMILY_CHECKED.load(Ordering::Relaxed);
    if PAD_FAMILY.load(Ordering::Relaxed) == 0 || now.saturating_sub(checked) >= PAD_FAMILY_RECHECK_MS {
        PAD_FAMILY_CHECKED.store(now, Ordering::Relaxed);
        PAD_FAMILY.store(if sony_hid_present() { 2 } else { 1 }, Ordering::Relaxed);
    }
    if PAD_FAMILY.load(Ordering::Relaxed) == 2 { HudDevice::PlayStation } else { HudDevice::Xbox }
}

fn sony_hid_present() -> bool {
    let entry = std::mem::size_of::<RawInputDeviceList>() as u32;
    let mut count = 0u32;
    if unsafe { GetRawInputDeviceList(std::ptr::null_mut(), &mut count, entry) } != 0 || count == 0 {
        return false;
    }
    let mut list = vec![RawInputDeviceList { device: std::ptr::null_mut(), kind: 0 }; count as usize];
    let got = unsafe { GetRawInputDeviceList(list.as_mut_ptr(), &mut count, entry) };
    if got == u32::MAX {
        return false;
    }
    list.iter().take(got as usize).filter(|d| d.kind == RIM_TYPEHID).any(|d| {
        let mut info = RidDeviceInfo {
            size: std::mem::size_of::<RidDeviceInfo>() as u32,
            kind: 0,
            vendor_id: 0,
            product_id: 0,
            version: 0,
            usage_page_usage: 0,
            _pad: [0; 2],
        };
        let mut size = info.size;
        let r = unsafe { GetRawInputDeviceInfoW(d.device, RIDI_DEVICEINFO, (&mut info as *mut RidDeviceInfo).cast(), &mut size) };
        r != u32::MAX && r != 0 && info.vendor_id == SONY_VENDOR_ID
    })
}

/// The device whose prompts to draw: the most recent of pad and keyboard/mouse input.
pub fn current() -> HudDevice {
    let pad = LAST_PAD_TICK.load(Ordering::Relaxed);
    let kb = LAST_KB_TICK.load(Ordering::Relaxed);
    match pick(pad, kb, unsafe { GetTickCount() }) {
        Some(HudDevice::KeyboardMouse) | None => HudDevice::KeyboardMouse,
        Some(_) => pad_family(),
    }
}

/// Pad wins when its last input is newer than the keyboard/mouse one (ticks compared by age, wrap-safe).
fn pick(pad_tick: u32, kb_tick: u32, now: u32) -> Option<HudDevice> {
    if pad_tick == 0 {
        return None;
    }
    if kb_tick == 0 {
        return Some(HudDevice::Xbox);
    }
    let pad_age = now.wrapping_sub(pad_tick);
    let kb_age = now.wrapping_sub(kb_tick);
    Some(if pad_age <= kb_age { HudDevice::Xbox } else { HudDevice::KeyboardMouse })
}

/// Name of a game keyboard code (70 + index into the exe's scan-code table).
fn key_name(code: i32) -> Option<String> {
    let scan = crate::key_conflict::scan_code_for_game_keyboard_code(code)?;
    let fixed = match scan {
        0x01 => "Esc", 0x0E => "Back", 0x0F => "Tab", 0x1C => "Enter", 0x1D => "Ctrl", 0x2A => "Shift", 0x36 => "RShift",
        0x38 => "Alt", 0x39 => "Space", 0x3A => "Caps", 0x9D => "RCtrl", 0xB8 => "RAlt", 0xC7 => "Home", 0xC8 => "Up",
        0xC9 => "PgUp", 0xCB => "Left", 0xCD => "Right", 0xCF => "End", 0xD0 => "Down", 0xD1 => "PgDn", 0xD2 => "Ins",
        0xD3 => "Del",
        _ => "",
    };
    if !fixed.is_empty() {
        return Some(fixed.into());
    }
    let mut buf = [0u16; 32];
    let lparam = ((scan as i32) & 0x7f) << 16 | if scan & 0x80 != 0 { 1 << 24 } else { 0 };
    let n = unsafe { GetKeyNameTextW(lparam, buf.as_mut_ptr(), buf.len() as i32) };
    let name = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
    // the HUD font is ASCII only
    (!name.is_empty() && name.is_ascii()).then_some(name)
}

fn mouse_name(code: i32) -> Option<&'static str> {
    Some(match code {
        2 => "LMB",
        1 => "RMB",
        8 => "MMB",
        9 => "WhUp",
        10 => "WhDn",
        _ => return None,
    })
}

/// Keyboard/mouse prompt for one game action entry {pad, kb modifier, kb key, mouse modifier, mouse key}.
pub fn keyboard_label(entry: &KeyConfigEntry) -> Option<String> {
    let with_mod = |modifier: i32, main: String| match modifier {
        m if m >= 70 => key_name(m).map(|n| format!("{n}+{main}")).unwrap_or(main),
        _ => main,
    };
    if entry[2] >= 70 {
        if let Some(n) = key_name(entry[2]) {
            return Some(with_mod(entry[1], n));
        }
    }
    mouse_name(entry[4]).map(|n| with_mod(entry[3], n.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b88_last_input_wins() {
        assert_eq!(pick(0, 100, 200), None);
        assert_eq!(pick(150, 0, 200), Some(HudDevice::Xbox));
        assert!(polled_key(0x01) && polled_key(0x41) && polled_key(0xA0));
        assert!(!polled_key(0xC3) && !polled_key(0xDA) && !polled_key(0x10));
        assert_eq!(pick(150, 100, 200), Some(HudDevice::Xbox));
        assert_eq!(pick(90, 100, 200), Some(HudDevice::KeyboardMouse));
        // tick wrap: pad 10 ms after a keyboard input just before the wrap
        assert_eq!(pick(5, u32::MAX - 4, 20), Some(HudDevice::Xbox));
    }

    #[test]
    fn b88_mouse_prompt_with_modifier() {
        // game defaults: attack = left mouse, guard = right mouse
        assert_eq!(keyboard_label(&[2009, 0, -1, 0, 2]).as_deref(), Some("LMB"));
        assert_eq!(keyboard_label(&[2008, 0, -1, 0, 1]).as_deref(), Some("RMB"));
        assert_eq!(keyboard_label(&[2008, 0, -1, 0, -1]), None);
    }
}
