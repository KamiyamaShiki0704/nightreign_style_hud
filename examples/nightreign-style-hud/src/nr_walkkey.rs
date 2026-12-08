// build.md B93 (user 2026-12-08: the NR sprint shares the game's own walk key "移动控制" = KeyAssignMenuItemParam
// key 0: a tap toggles the sprint, holding it walks as the game already does). HKS has no input for a configurable
// action, so the DLL reads the live key configuration (key_conflict.rs) and keeps marker 884135 on the local player
// while that key (keyboard, mouse or pad slot) is held and the game window has focus; core-sprint tells tap from hold.

const WALKKEY_SP_HELD: i32 = 884135;
const WALKKEY_ENTRY: usize = 0;
const WALKKEY_REFRESH_SECS: f32 = 1.0;

struct WalkKeyState {
    entry: Option<crate::key_conflict::KeyConfigEntry>,
    read_at: Option<Instant>,
    logged: Option<crate::key_conflict::KeyConfigEntry>,
}

static WALKKEY_STATE: Mutex<WalkKeyState> = Mutex::new(WalkKeyState { entry: None, read_at: None, logged: None });

#[link(name = "user32")]
unsafe extern "system" {
    fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
    #[link_name = "GetAsyncKeyState"]
    fn walkkey_async_key_state(vk: i32) -> i16;
}

/// DirectInput scan code (extended keys have bit 7 set) -> virtual key.
fn walkkey_vk_for_scan(scan: u8) -> Option<i32> {
    let code = if scan & 0x80 != 0 { 0xE000 | (scan & 0x7F) as u32 } else { scan as u32 };
    let vk = unsafe { MapVirtualKeyW(code, 3) }; // MAPVK_VSC_TO_VK_EX
    (vk != 0).then_some(vk as i32)
}

/// Game mouse code (key_conflict.rs: 2 left, 1 right, 8 middle) -> virtual key.
fn walkkey_vk_for_mouse(code: i32) -> Option<i32> {
    match code {
        2 => Some(0x01),
        1 => Some(0x02),
        8 => Some(0x04),
        _ => None,
    }
}

fn walkkey_held(entry: &crate::key_conflict::KeyConfigEntry) -> bool {
    let down = |vk: i32| unsafe { walkkey_async_key_state(vk) } as u16 & 0x8000 != 0;
    // B93c: the live entry of "移动控制" reads [-1, 113, 0, 0, 0] with the key (Z = 113) in field 1, not field 2 as the
    // {pad, kbMod, kb, msMod, ms} comment of key_conflict.rs says, so either keyboard field / either mouse field counts.
    let key = |code: i32| crate::key_conflict::scan_code_for_game_keyboard_code(code).and_then(walkkey_vk_for_scan).is_some_and(down);
    let keyboard = key(entry[1]) || key(entry[2]);
    let mouse = walkkey_vk_for_mouse(entry[3]).is_some_and(down) || walkkey_vk_for_mouse(entry[4]).is_some_and(down);
    keyboard || mouse || crate::nightfarer_input::game_pad_code_down(entry[0])
}

/// Per frame, local player.
fn nr_walkkey_frame(player: &mut PlayerIns, now: Instant) {
    let Ok(mut st) = WALKKEY_STATE.try_lock() else { return };
    if st.read_at.is_none_or(|t| (now - t).as_secs_f32() >= WALKKEY_REFRESH_SECS) {
        st.read_at = Some(now);
        if let Some(config) = crate::key_conflict::read_game_key_config() {
            st.entry = Some(config[WALKKEY_ENTRY]);
        }
        if st.entry != st.logged {
            st.logged = st.entry;
            log_line(format!("[nightfarer] walk key (sprint toggle): {:?} {{pad, kbMod, kb, msMod, ms}}", st.entry));
        }
    }
    let held = st.entry.as_ref().is_some_and(walkkey_held) && crate::nightfarer_input::game_has_focus();
    drop(st);
    let has = chr_has_speffect(&player.chr_ins, WALKKEY_SP_HELD);
    if held && !has {
        player.chr_ins.apply_speffect(WALKKEY_SP_HELD, true);
    } else if !held && has {
        player.chr_ins.remove_speffect(WALKKEY_SP_HELD);
    }
}
