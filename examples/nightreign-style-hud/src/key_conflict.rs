//! Nightfarer skill / ultimate bindings: refuse an input the game's own key configuration already uses
//! (Transplantation feat-nr-nightfarers-to-er build.md B80, user 2026-11-26: "the new keys do not forbid conflicting
//! keys" -> chosen: refuse the duplicate when it is assigned in the settings, no runtime input interception).
//!
//! ERNativeUI deliberately allows duplicate assignments and offers no query of the game's bindings, so the game's
//! live key configuration is read here (ER 2.7.2.0, static RE 2026-11-26, Saved/.../20261126-key-conflict/):
//!   - CS::CSKeyConfigSaveLoad vfunc 3/4 (0x23f280 / 0x23f220) serialize an FD4 singleton held at RVA 0x3d64f28
//!     (`mov rcx,[rip+..]` at 0x23f286); the serializer 0x2434a0 writes 26 entries of 0x14 bytes from +0x440:
//!     {pad key, keyboard modifier, keyboard key, mouse modifier, mouse key}, index = KeyAssignMenuItemParam.key 0-25.
//!   - Game key codes: keyboard = 70 + index in the scan-code table at RVA 0x3c4ba10 (KEYBOARD_SCAN_CODES below,
//!     copied from the exe); controller 2000-2011 buttons, 3000/3001 L2/R2 (KeyAssignParam_TypeA defaults); mouse
//!     2 left, 1 right, 8 middle, 9/10 wheel up/down (mouse buttons 4/5: code unknown, not checked).

/// RVA of the `mov rcx,[rip+disp]` that loads the key configuration singleton, and its first three bytes.
const KEY_CONFIG_LOAD_RVA: usize = 0x23f286;
const KEY_CONFIG_LOAD_OPCODE: [u8; 3] = [0x48, 0x8b, 0x0d];
/// Expected singleton slot for ER 2.7.2.0 (checked against the decoded instruction).
const KEY_CONFIG_SLOT_RVA: usize = 0x3d64f28;
const KEY_CONFIG_ENTRIES_OFFSET: usize = 0x440;
const KEY_CONFIG_ENTRY_SIZE: usize = 0x14;
pub const KEY_CONFIG_ENTRY_COUNT: usize = 26;

/// Game keyboard code 70 + i -> DirectInput scan code (eldenring.exe 2.7.2.0 RVA 0x3c4ba10, 144 entries).
const KEYBOARD_SCAN_CODES: [u8; 144] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30,
    31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58,
    59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 86, 87, 88,
    100, 101, 102, 112, 115, 121, 123, 125, 126, 141, 144, 145, 146, 147, 148, 149, 150, 151, 153, 156, 157, 160,
    161, 162, 164, 174, 176, 178, 179, 181, 183, 184, 197, 199, 200, 201, 203, 205, 207, 208, 209, 210, 211, 219,
    220, 221, 222, 223, 227, 229, 230, 231, 232, 233, 234, 235, 236, 237,
];

/// Chinese labels of the game's configurable actions (KeyAssignMenuItemParam.key).
const ACTION_NAMES: [&str; KEY_CONFIG_ENTRY_COUNT] = [
    "移动控制", "前进", "后退", "向左移动", "向右移动", "蹲下/起身", "后跳、翻滚、冲刺", "跳跃",
    "移动视角（上）", "移动视角（下）", "移动视角（左）", "移动视角（右）", "重置视角、锁定/解除锁定",
    "切换魔法/祷告", "切换道具", "切换右手武器", "切换左手武器", "攻击（右手、双手武器）",
    "重攻击（右手、双手武器）", "防御（左手武器）", "战技", "使用道具", "事件动作（调查、打开等）",
    "游戏操作 23", "主菜单", "地图",
];

/// One game binding entry: {pad key, keyboard modifier, keyboard key, mouse modifier, mouse key}.
pub type KeyConfigEntry = [i32; 5];

/// ERNativeUI keyboard key -> DirectInput scan code.
fn erui_key_scan_code(key: u32) -> Option<u8> {
    Some(match key {
        1..=9 => key as u8 + 1, // DIGIT_1..9 -> 0x02..0x0A
        10 => 0x0B,             // DIGIT_0
        11 => 0x0E,             // BACKSPACE
        12 => 0x0F,             // TAB
        13..=22 => [0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19][(key - 13) as usize], // Q..P
        23 => 0x1C, // ENTER
        24 => 0x1D, // LEFT_CONTROL
        25..=33 => [0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26][(key - 25) as usize], // A..L
        34 => 0x2A, // LEFT_SHIFT
        35..=41 => [0x2C, 0x2D, 0x2E, 0x2F, 0x30, 0x31, 0x32][(key - 35) as usize], // Z..M
        42 => 0x36, // RIGHT_SHIFT
        43 => 0x38, // LEFT_ALT
        44 => 0x39, // SPACE
        45..=55 => [0x47, 0x48, 0x49, 0x4B, 0x4C, 0x4D, 0x4F, 0x50, 0x51, 0x52, 0x9C][(key - 45) as usize], // NUMPAD 7..0, ENTER
        56 => 0x9D, // RIGHT_CONTROL
        57 => 0xB8, // RIGHT_ALT
        58..=67 => [0xC7, 0xC8, 0xC9, 0xCB, 0xCD, 0xCF, 0xD0, 0xD1, 0xD2, 0xD3][(key - 58) as usize], // HOME..DELETE
        68 => 0x37, // NUMPAD_MULTIPLY
        69 => 0x4A, // NUMPAD_SUBTRACT
        70 => 0x4E, // NUMPAD_ADD
        71 => 0x53, // NUMPAD_DECIMAL
        72 => 0xB5, // NUMPAD_DIVIDE
        _ => return None,
    })
}

/// Game keyboard code (70 + table index) -> DirectInput scan code.
pub fn scan_code_for_game_keyboard_code(code: i32) -> Option<u8> {
    KEYBOARD_SCAN_CODES.get(usize::try_from(code.checked_sub(70)?).ok()?).copied()
}

/// ERNativeUI keyboard key -> game keyboard code.
pub fn game_keyboard_code(key: u32) -> Option<i32> {
    let scan = erui_key_scan_code(key)?;
    KEYBOARD_SCAN_CODES.iter().position(|&c| c == scan).map(|i| 70 + i as i32)
}

/// ERNativeUI controller button -> game pad code.
pub fn game_pad_code(button: u32) -> Option<i32> {
    Some(match button {
        1..=10 => 1999 + button as i32, // DPAD up/down/left/right, face S/E/W/N, L1, R1 -> 2000..2009
        11 => 3000,                     // L2
        12 => 3001,                     // R2
        13 => 2010,                     // L3
        14 => 2011,                     // R3
        _ => return None,
    })
}

/// ERNativeUI mouse button -> game mouse code (buttons 4/5 unknown).
pub fn game_mouse_code(button: u32) -> Option<i32> {
    Some(match button {
        1 => 2,  // left
        2 => 1,  // right
        3 => 8,  // middle
        6 => 9,  // wheel up
        7 => 10, // wheel down
        _ => return None,
    })
}

/// Device of a binding slot: 0 controller, 1 keyboard, 2 mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Controller,
    Keyboard,
    Mouse,
}

/// The game's configurable action already using this input, if any (modifier combinations count as a use of the key).
pub fn conflicting_action(config: &[KeyConfigEntry], device: Device, input: u32) -> Option<&'static str> {
    let (code, field) = match device {
        Device::Controller => (game_pad_code(input)?, 0),
        Device::Keyboard => (game_keyboard_code(input)?, 2),
        Device::Mouse => (game_mouse_code(input)?, 4),
    };
    config
        .iter()
        .take(KEY_CONFIG_ENTRY_COUNT)
        .position(|entry| entry[field] == code)
        .map(|index| ACTION_NAMES[index])
}

/// Live key configuration of the game, or None when the layout check fails or the singleton is not built yet.
pub fn read_game_key_config() -> Option<[KeyConfigEntry; KEY_CONFIG_ENTRY_COUNT]> {
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    if base == 0 {
        return None;
    }
    let site = base + KEY_CONFIG_LOAD_RVA;
    let opcode = unsafe { std::slice::from_raw_parts(site as *const u8, 3) };
    if opcode != KEY_CONFIG_LOAD_OPCODE {
        return None;
    }
    let disp = unsafe { std::ptr::read_unaligned((site + 3) as *const i32) };
    let slot = (site as isize + 7 + disp as isize) as usize;
    if slot != base + KEY_CONFIG_SLOT_RVA {
        return None;
    }
    let object = unsafe { std::ptr::read_unaligned(slot as *const usize) };
    if object == 0 {
        return None;
    }
    let mut out = [[0i32; 5]; KEY_CONFIG_ENTRY_COUNT];
    for (i, entry) in out.iter_mut().enumerate() {
        let at = object + KEY_CONFIG_ENTRIES_OFFSET + i * KEY_CONFIG_ENTRY_SIZE;
        for (k, value) in entry.iter_mut().enumerate() {
            *value = unsafe { std::ptr::read_unaligned((at + k * 4) as *const i32) };
        }
    }
    Some(out)
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut core::ffi::c_void;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// KeyAssignParam_TypeA defaults (GA regulation, 2026-11-26): W 86, S 100, A 99, D 101, Q 85, E 87, R 88,
    /// arrow up 190, left 192, right 193, down 195.
    #[test]
    fn b80_keyboard_codes_match_the_game_defaults() {
        assert_eq!(game_keyboard_code(14), Some(86)); // W
        assert_eq!(game_keyboard_code(26), Some(100)); // S
        assert_eq!(game_keyboard_code(25), Some(99)); // A
        assert_eq!(game_keyboard_code(27), Some(101)); // D
        assert_eq!(game_keyboard_code(13), Some(85)); // Q
        assert_eq!(game_keyboard_code(15), Some(87)); // E
        assert_eq!(game_keyboard_code(16), Some(88)); // R
        assert_eq!(game_keyboard_code(59), Some(190)); // up
        assert_eq!(game_keyboard_code(61), Some(192)); // left
        assert_eq!(game_keyboard_code(62), Some(193)); // right
        assert_eq!(game_keyboard_code(64), Some(195)); // down
        assert_eq!(game_keyboard_code(7), Some(77)); // digit 7 -> scan 0x08
        for key in 1..73 {
            assert!(game_keyboard_code(key).is_some(), "key {key}");
        }
    }

    #[test]
    fn b80_conflicts_follow_the_game_entries() {
        let mut config = [[-1, 0, -1, 0, 0]; KEY_CONFIG_ENTRY_COUNT];
        config[7] = [2004, 0, 126, 0, 0]; // jump: south / space
        config[17] = [2009, 0, -1, 0, 2]; // attack: R1 / left mouse
        config[18] = [3001, 0, -1, 1, 2]; // strong attack: R2 / modifier + left mouse
        assert_eq!(conflicting_action(&config, Device::Keyboard, 44), Some("跳跃"));
        assert_eq!(conflicting_action(&config, Device::Controller, 5), Some("跳跃"));
        assert_eq!(conflicting_action(&config, Device::Controller, 12), Some("重攻击（右手、双手武器）"));
        assert_eq!(conflicting_action(&config, Device::Mouse, 1), Some("攻击（右手、双手武器）"));
        assert_eq!(conflicting_action(&config, Device::Keyboard, 7), None);
        assert_eq!(conflicting_action(&config, Device::Mouse, 4), None);
    }
}
