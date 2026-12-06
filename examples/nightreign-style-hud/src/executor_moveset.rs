// Executor DemonSword-stance moveset (Transplantation feat-nr-nightfarers-to-er, stage 2, worker 2026-11-19).
//
// NR (nightreign.exe static RE, Saved/.../20261119-executor-stage2/re): while IsDemonSwordMode (hero type 8 and an SpEffect
// with stateInfo 609 = 707060, kept on by the stance layer 579000/579001), PlayerIns vfunc+0x270 GetMotionCategory(kind)
// (0x66cc70) returns the skill weapon's (60700000) heroMovesetOverrideID 278 for kinds 0/1 (left/right weapon category) and
// its wepmotionBothHandId 10 for kind 2 (hand-style category). W_AttackBothLight1..5 (WeaponCategoryHandStyle CMSGs) then
// play c0000 a278_032000..032040, the Executor's own katana moveset; behaviors/attack power come from the skill weapon
// (a278 attacks are Source 3 -> ChrAsm slot 10 -> 88970000 here, nightfarer_slots.rs).
//
// ER 2.7.2.0: the same getter is PlayerIns vfunc+0x248 (0x657bb0: mov rcx,[rcx+0x630]; jmp 0x4d1ef0 = int[3] by kind),
// called by the clip offset function 0x41ee60 (`call [r10+0x248]`, imul 1e6). No direct calls (refs: PlayerIns vftable
// 0x2a81cb0 slot 73 and ReplayGhostIns 0x2a4e558 slot 73). This module swaps the PlayerIns vftable slot for a function that
// returns NR's values for the local player while the Executor marker 880700 and 707060 are on, and calls the original
// otherwise. ER keeps its existence fallback (0x3f1f70: the weapon's spAtkcategory section first, then the 278 section,
// then a048/a023); NR skips it in the mode (0x406210).
//
// 2026-11-20 (log: stance R2 played 125032500, i.e. the hand weapon's spAtkcategory section 125 won over a278_032500): the
// resolver 0x3f1f70 (chr rcx, kind edx, anim id r8d -> anim id) is entered through an ilhook jmp-to-ret hook. For the
// local Executor in the mode, kinds 0/1 and an a278 id the GA a278.tae actually has (EXECUTOR_A278_ANIMS), the hook routes
// to an identity function, as NR does; any other id (e.g. 032310 stealth, 035000 left attack) keeps ER's fallback chain.

const EXECUTOR_ROLE_MARKER: i32 = 880700;
const EXECUTOR_MODE_MARKER: i32 = 707060;
const EXECUTOR_MOVESET_CATEGORY: i32 = 278;
const EXECUTOR_HAND_STYLE_CATEGORY: i32 = 10;
/// ER 2.7.2.0 PlayerIns vftable (RTTI CS::PlayerIns) and its GetMotionCategory slot (+0x248).
const PLAYER_INS_VFTABLE_RVA: usize = 0x2a81cb0;
const MOTION_CATEGORY_SLOT: usize = 0x248;
const MOTION_CATEGORY_FN_RVA: usize = 0x657bb0;
const MOTION_CATEGORY_FN_BYTES: [u8; 7] = [0x48, 0x8b, 0x89, 0x30, 0x06, 0x00, 0x00];

/// ER 2.7.2.0 motion-section resolver and its prologue (push rbp/rsi/rdi/r14/r15; mov rbp,rsp).
const MOTION_RESOLVE_FN_RVA: usize = 0x3f1f70;
const MOTION_RESOLVE_FN_BYTES: [u8; 11] = [0x40, 0x55, 0x56, 0x57, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8b, 0xec];
/// Entries of GA c0000.anibnd a278.tae (build entry executor_a278 = NR a278, 39 ids), sorted for binary search.
const EXECUTOR_A278_ANIMS: [i32; 39] = [
    31700, 31710, 31719, 31720, 31730, 31750, 31760, 32000, 32010, 32020, 32030, 32040, 32200, 32210, 32300, 32400, 32500,
    32505, 32510, 32515, 32700, 33030, 33040, 33050, 33060, 33070, 33071, 33072, 33081, 33082, 33230, 33240, 33250, 33260,
    33270, 33271, 33272, 33281, 33282,
];
const EXECUTOR_RESOLVE_LOG_LIMIT: u32 = 8;

static EXECUTOR_MOVESET_ACTIVE: AtomicBool = AtomicBool::new(false);
static EXECUTOR_MOVESET_PLAYER: AtomicUsize = AtomicUsize::new(0);
static EXECUTOR_MOTION_CATEGORY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static EXECUTOR_RESOLVE_LOGGED: AtomicU32 = AtomicU32::new(0);
static INSTALL_EXECUTOR_MOVESET: Once = Once::new();
static EXECUTOR_PLAYER_VFTABLE: AtomicUsize = AtomicUsize::new(0);

/// Whether `chr` plays the DemonSword moveset now. The local player: the per-frame flag. B69 (co-op): another PlayerIns
/// on this machine (a remote Executor) when its own role and stance markers are visible here; when they are not synced
/// it keeps ER's weapon moveset as before.
fn executor_mode_on(chr: usize) -> bool {
    if chr == 0 {
        return false;
    }
    if chr == EXECUTOR_MOVESET_PLAYER.load(Ordering::Relaxed) {
        return EXECUTOR_MOVESET_ACTIVE.load(Ordering::Relaxed);
    }
    let vftable = EXECUTOR_PLAYER_VFTABLE.load(Ordering::Relaxed);
    if vftable == 0 || unsafe { std::ptr::read_unaligned(chr as *const usize) } != vftable {
        return false;
    }
    let chr = unsafe { &*(chr as *const ChrIns) };
    chr_has_speffect(chr, EXECUTOR_ROLE_MARKER) && chr_has_speffect(chr, EXECUTOR_MODE_MARKER)
}

/// Whether the resolver keeps `anim` as is (NR 0x406210 in the mode): mode on, local Executor, weapon kinds 0/1 and an id of
/// the a278 section that exists. Everything else goes through ER's fallback chain.
fn executor_a278_keeps(active: bool, is_player: bool, kind: i32, anim: i32) -> bool {
    active
        && is_player
        && (kind == 0 || kind == 1)
        && anim >= 0
        && anim / 1_000_000 == EXECUTOR_MOVESET_CATEGORY
        && EXECUTOR_A278_ANIMS.binary_search(&(anim % 1_000_000)).is_ok()
}

unsafe extern "C" fn executor_motion_resolve_identity(_chr: usize, _kind: i32, anim: i32) -> i32 {
    anim
}

fn executor_motion_resolve_destination(regs: *mut ilhook::x64::Registers, original: usize) -> usize {
    hook_perf!("motion resolve (executor)");
    let regs = unsafe { &*regs };
    let kind = regs.rdx as u32 as i32;
    let anim = regs.r8 as u32 as i32;
    // only weapon kinds of an a278 id can be kept; check the character (SpEffect walk) after the cheap filters
    if !executor_a278_keeps(true, true, kind, anim) || !executor_mode_on(regs.rcx as usize) {
        return original;
    }
    if EXECUTOR_RESOLVE_LOGGED.fetch_add(1, Ordering::Relaxed) < EXECUTOR_RESOLVE_LOG_LIMIT {
        log_line(format!("[nightfarer] Executor a278 resolve: kind {kind} anim {anim} kept (no hand-weapon section fallback)"));
    }
    executor_motion_resolve_identity as *const () as usize
}

fn install_executor_motion_resolve(image: usize) {
    let site = image + MOTION_RESOLVE_FN_RVA;
    let bytes = unsafe { std::slice::from_raw_parts(site as *const u8, MOTION_RESOLVE_FN_BYTES.len()) };
    if bytes != MOTION_RESOLVE_FN_BYTES {
        log_line("[nightfarer] Executor a278 resolve hook skipped: resolver bytes differ (not ER 2.7.2.0?)");
        return;
    }
    match unsafe {
        ilhook::x64::hook_closure_jmp_to_ret(
            site,
            |regs: *mut ilhook::x64::Registers, original: usize| executor_motion_resolve_destination(regs, original),
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    } {
        Ok(hook) => {
            std::mem::forget(hook);
            log_line(format!("[nightfarer] Executor a278 resolve hook installed at 0x{MOTION_RESOLVE_FN_RVA:X}"));
        }
        Err(error) => log_line(format!("[nightfarer] Executor a278 resolve hook failed: {error:?}")),
    }
}

unsafe extern "C" fn executor_motion_category(this: usize, kind: i32) -> i32 {
    hook_perf!("motion category (executor)");
    if (kind == 0 || kind == 1 || kind == 2) && executor_mode_on(this) {
        match kind {
            0 | 1 => return EXECUTOR_MOVESET_CATEGORY,
            2 => return EXECUTOR_HAND_STYLE_CATEGORY,
            _ => {}
        }
    }
    let original: unsafe extern "C" fn(usize, i32) -> i32 =
        unsafe { std::mem::transmute(EXECUTOR_MOTION_CATEGORY_ORIGINAL.load(Ordering::Relaxed)) };
    unsafe { original(this, kind) }
}

fn install_executor_moveset_once() {
    INSTALL_EXECUTOR_MOVESET.call_once(|| {
        let image = Program::current().image().as_ptr() as usize;
        install_executor_motion_resolve(image);
        let original = image + MOTION_CATEGORY_FN_RVA;
        let fn_bytes = unsafe { std::slice::from_raw_parts(original as *const u8, MOTION_CATEGORY_FN_BYTES.len()) };
        let slot = (image + PLAYER_INS_VFTABLE_RVA + MOTION_CATEGORY_SLOT) as *mut usize;
        let current = unsafe { std::ptr::read_unaligned(slot) };
        if fn_bytes != MOTION_CATEGORY_FN_BYTES || current != original {
            log_line(format!(
                "[nightfarer] Executor moveset override skipped: getter bytes {} / slot 0x{:X} (not ER 2.7.2.0?)",
                if fn_bytes == MOTION_CATEGORY_FN_BYTES { "match" } else { "differ" },
                current.wrapping_sub(image)
            ));
            return;
        }
        EXECUTOR_MOTION_CATEGORY_ORIGINAL.store(original, Ordering::Relaxed);
        EXECUTOR_PLAYER_VFTABLE.store(image + PLAYER_INS_VFTABLE_RVA, Ordering::Relaxed);
        use windows::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};
        let mut old = PAGE_PROTECTION_FLAGS(0);
        if unsafe { VirtualProtect(slot as *const std::ffi::c_void, 8, PAGE_READWRITE, &mut old) }.is_err() {
            log_line("[nightfarer] Executor moveset override failed: VirtualProtect");
            return;
        }
        unsafe { std::ptr::write_unaligned(slot, executor_motion_category as usize) };
        let mut restored = PAGE_PROTECTION_FLAGS(0);
        let _ = unsafe { VirtualProtect(slot as *const std::ffi::c_void, 8, old, &mut restored) };
        log_line("[nightfarer] Executor moveset override installed (PlayerIns vfunc+0x248 -> category 278 / hand style 10 in the DemonSword mode)");
    });
}

/// Per frame before behavior (from update_nightfarer_slots): the local player and whether the stance is up.
fn update_executor_moveset(player: &PlayerIns) {
    install_executor_moveset_once();
    let chr = &player.chr_ins;
    let active = chr_has_speffect(chr, EXECUTOR_ROLE_MARKER) && chr_has_speffect(chr, EXECUTOR_MODE_MARKER);
    EXECUTOR_MOVESET_PLAYER.store(player as *const PlayerIns as usize, Ordering::Relaxed);
    if EXECUTOR_MOVESET_ACTIVE.swap(active, Ordering::Relaxed) != active {
        log_line(format!("[nightfarer] Executor DemonSword moveset {}", if active { "on (a278)" } else { "off" }));
    }
}

#[cfg(test)]
mod executor_moveset_tests {
    use super::*;

    #[test]
    fn a278_table_is_sorted_and_unique() {
        assert!(EXECUTOR_A278_ANIMS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a278_ids_are_kept_only_in_the_mode_for_the_player_and_weapon_kinds() {
        // stance R1 hit 3 and R2: kept (no hand-weapon spAtkcategory section first)
        assert!(executor_a278_keeps(true, true, 1, 278_032_020));
        assert!(executor_a278_keeps(true, true, 0, 278_032_500));
        // not in a278 (stealth 032310, left attack 035000, sixth hit 032050): ER fallback
        assert!(!executor_a278_keeps(true, true, 1, 278_032_310));
        assert!(!executor_a278_keeps(true, true, 0, 278_035_000));
        assert!(!executor_a278_keeps(true, true, 1, 278_032_050));
        // other sections, kind 2 (hand style), other characters, mode off
        assert!(!executor_a278_keeps(true, true, 1, 125_032_500));
        assert!(!executor_a278_keeps(true, true, 2, 278_032_000));
        assert!(!executor_a278_keeps(true, false, 1, 278_032_000));
        assert!(!executor_a278_keeps(false, true, 1, 278_032_000));
        assert!(!executor_a278_keeps(true, true, 1, -1));
    }
}
