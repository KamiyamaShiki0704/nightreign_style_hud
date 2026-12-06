// Transplantation feat-nr-nightfarers-to-er build.md B68 (user 2026-11-24: multiplayer = Seamless Co-op).
// Multiplayer guards. Outside a session every check here answers "local" so single-player behavior is unchanged.
//   * session: CSSessionManager.lobby_state (3 Host, 6 Client); Seamless Co-op runs on the game's own session manager.
//   * bullets: the local player's TAE bullet events stamp a time (bullet_source_hook); in a session a spawned bullet
//     whose owner is not the player (TAE weapon-behavior bullets) counts as local only right after such an event.
//   * damage: the HitIns dispatcher (rcx victim module, rdx source chr, r8 damage data) records whether the source is
//     the local player; in a session the damage process hook only counts hits that went through it from the local player.
//   * published pointers: cleared when there is no main player or revenant_cleanup's session generation moves.

static COOP_LOBBY_STATE: AtomicU32 = AtomicU32::new(0);
static COOP_GENERATION_SEEN: AtomicU64 = AtomicU64::new(u64::MAX);
static COOP_LOCAL_BULLET_EVENT_US: AtomicU64 = AtomicU64::new(0);
static COOP_BULLET_LOGS: AtomicU32 = AtomicU32::new(0);
static COOP_DISPATCHES: Mutex<[(usize, bool, u64); 8]> = Mutex::new([(0, false, 0); 8]);
static COOP_DISPATCH_NEXT: AtomicUsize = AtomicUsize::new(0);
static COOP_DMG_LOCAL: AtomicU32 = AtomicU32::new(0);
static COOP_DMG_OTHER: AtomicU32 = AtomicU32::new(0);
static COOP_DMG_UNMATCHED: AtomicU32 = AtomicU32::new(0);
static COOP_DMG_REPORTED: AtomicU64 = AtomicU64::new(0);

/// A bullet spawned this long after the local player's bullet event still belongs to it (same or next frame).
const COOP_LOCAL_BULLET_WINDOW_US: u64 = 50_000;
/// A damage process this long after its dispatch is matched to it.
const COOP_DISPATCH_MATCH_US: u64 = 100_000;
const COOP_BULLET_LOG_LIMIT: u32 = 40;

fn coop_now_us() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_micros() as u64 + 1
}

fn coop_state_name(state: u32) -> &'static str {
    match state {
        0 => "none",
        1 => "creating",
        2 => "create failed",
        3 => "host",
        4 => "joining",
        5 => "join failed",
        6 => "client",
        7 => "leaving",
        8 => "leave failed",
        _ => "unknown",
    }
}

fn coop_in_session_state(state: u32) -> bool {
    matches!(state, 3 | 6)
}

pub(crate) fn coop_in_session() -> bool {
    coop_in_session_state(COOP_LOBBY_STATE.load(Ordering::Relaxed))
}

/// Joined someone else's world: enemies (and their HP) belong to the host.
pub(crate) fn coop_is_client() -> bool {
    COOP_LOBBY_STATE.load(Ordering::Relaxed) == 6
}

/// Main thread, once per frame (before behavior).
fn coop_frame(world_chr_man: &WorldChrMan) {
    let state = unsafe { CSSessionManager::instance() }.ok().map_or(0, |manager| unsafe {
        std::ptr::read_unaligned(std::ptr::addr_of!(manager.lobby_state) as *const u32)
    });
    let old = COOP_LOBBY_STATE.swap(state, Ordering::Relaxed);
    if old != state {
        log_line(format!(
            "[coop] session {} -> {} (guards {})",
            coop_state_name(old),
            coop_state_name(state),
            if coop_in_session_state(state) { "on" } else { "off" }
        ));
        COOP_BULLET_LOGS.store(0, Ordering::Relaxed);
        coop_report_damage(true);
    }

    let generation = revenant_cleanup::generation();
    if COOP_GENERATION_SEEN.swap(generation, Ordering::Relaxed) != generation
        || world_chr_man.main_player.is_none()
    {
        coop_clear_published_pointers();
    }
    coop_flush_native(world_chr_man);
    coop_report_damage(false);
}

/// Pointers other hooks read between frames; each is published again by its owner while it is valid.
fn coop_clear_published_pointers() {
    NIGHTFARER_PLAYER_CHR.store(0, Ordering::Relaxed);
    NIGHTFARER_PLAYER_HANDLE.store(0, Ordering::Relaxed);
    PLAYER_MODEL_INS.store(0, Ordering::Relaxed);
    NRV_PLAYER_CHR.store(0, Ordering::Relaxed);
    NRV_PLAYER_PHYS.store(0, Ordering::Relaxed);
    FOOKSHOT_PULL_KB.store(0, Ordering::Relaxed);
    FOOKSHOT_PULL_CHR.store(0, Ordering::Relaxed);
    COOP_LOCAL_BULLET_EVENT_US.store(0, Ordering::Relaxed);
    if let Ok(mut queue) = COOP_NATIVE_QUEUE.lock() {
        queue.clear();
    }
    if let Ok(mut carry) = COOP_HP_CARRY.lock() {
        carry.clear();
    }
    if let Ok(mut dispatches) = COOP_DISPATCHES.lock() {
        *dispatches = [(0, false, 0); 8];
    }
}

/// bullet_source_hook: the local player runs a TAE bullet event (any source).
fn coop_note_local_bullet_event() {
    COOP_LOCAL_BULLET_EVENT_US.store(coop_now_us(), Ordering::Relaxed);
}

fn coop_bullet_owner_is_local(since_local_event_us: Option<u64>) -> bool {
    since_local_event_us.is_some_and(|age| age <= COOP_LOCAL_BULLET_WINDOW_US)
}

/// A spawned bullet whose owner handle is not the local player: may the local hero logic treat it as its own?
fn coop_allow_unowned_bullet(kind: &str, bullet_id: i32) -> bool {
    let stamp = COOP_LOCAL_BULLET_EVENT_US.load(Ordering::Relaxed);
    let age = (stamp != 0).then(|| coop_now_us().saturating_sub(stamp));
    let session = coop_in_session();
    let allowed = !session || coop_bullet_owner_is_local(age);
    if COOP_BULLET_LOGS.fetch_add(1, Ordering::Relaxed) < COOP_BULLET_LOG_LIMIT {
        log_line(format!(
            "[coop] {kind} bullet {bullet_id}: owner not the player, last local bullet event {} -> {}",
            age.map_or("none".to_string(), |a| format!("{:.1} ms ago", a as f32 / 1000.0)),
            if allowed { "local" } else { "not ours (session)" }
        ));
    }
    allowed
}

/// HitIns dispatcher, forwarded hits only.
fn coop_note_dispatch(damage_data: usize, source_chr: usize) {
    if damage_data == 0 {
        return;
    }
    let local = source_chr != 0 && source_chr == NIGHTFARER_PLAYER_CHR.load(Ordering::Relaxed);
    let Ok(mut dispatches) = COOP_DISPATCHES.try_lock() else { return };
    let slot = COOP_DISPATCH_NEXT.fetch_add(1, Ordering::Relaxed) % dispatches.len();
    dispatches[slot] = (damage_data, local, coop_now_us());
}

fn coop_match_dispatch(records: &mut [(usize, bool, u64)], damage_data: usize, now_us: u64) -> Option<bool> {
    let index = records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.0 == damage_data && now_us.saturating_sub(r.2) <= COOP_DISPATCH_MATCH_US)
        .max_by_key(|(_, r)| r.2)
        .map(|(i, _)| i)?;
    let local = records[index].1;
    records[index] = (0, false, 0);
    Some(local)
}

/// Damage process hook: does this damage count for the local hero (charge, Recluse, Duchess/Scholar/Ironeye records)?
fn coop_damage_from_local(damage_data: usize) -> bool {
    if !coop_in_session() {
        return true;
    }
    let matched = COOP_DISPATCHES
        .try_lock()
        .ok()
        .and_then(|mut records| coop_match_dispatch(&mut records[..], damage_data, coop_now_us()));
    match matched {
        Some(true) => {
            COOP_DMG_LOCAL.fetch_add(1, Ordering::Relaxed);
            true
        }
        Some(false) => {
            COOP_DMG_OTHER.fetch_add(1, Ordering::Relaxed);
            false
        }
        None => {
            COOP_DMG_UNMATCHED.fetch_add(1, Ordering::Relaxed);
            false
        }
    }
}

/// Every 10 s in a session (and on a session change): damage events counted / skipped.
fn coop_report_damage(force: bool) {
    let now = coop_now_us();
    let last = COOP_DMG_REPORTED.load(Ordering::Relaxed);
    if !force && (!coop_in_session() || now.saturating_sub(last) < 10_000_000) {
        return;
    }
    COOP_DMG_REPORTED.store(now, Ordering::Relaxed);
    let local = COOP_DMG_LOCAL.swap(0, Ordering::Relaxed);
    let other = COOP_DMG_OTHER.swap(0, Ordering::Relaxed);
    let unmatched = COOP_DMG_UNMATCHED.swap(0, Ordering::Relaxed);
    if local + other + unmatched > 0 {
        log_line(format!(
            "[coop] damage events: local attacker {local}, other attacker {other}, no local dispatch {unmatched}"
        ));
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// B69: native channel for characters this machine does not own (a co-op client's view of the host's enemies). Writing
// their HP/SpEffects only changes the local copy (the host keeps the real ones), so hero logic queues carrier bullets
// instead: the local player shoots a zero-damage bullet at the enemy and the bullet's SpEffect does the work; the engine
// sends that hit to the owner like any attack. HP damage uses the fixed-point ladder 889200000 + 10k + d (changeHpPoint
// d*10^k, d 1..9, k 0..5; two rows per target and frame, the rest carried to the next frame). SpEffects use
// COOP_CARRIERS. Every row is fixed (closure-plan-coop.json); runtime param edits would stay on this machine.
// nightfarer_debug.ini `coop_native=1` sends every enemy through it offline, to check the carriers in single player.

const COOP_HP_LADDER_BASE: i32 = 889200000;
const COOP_HP_LADDER_MAX_EXP: u32 = 5;
/// SpEffect the hero logic applies to an enemy -> carrier bullet (spEffectId0 = the SpEffect or its copy).
const COOP_CARRIERS: [(i32, i32); 6] = [
    (880218, 889200201), // Ironeye weakness mark (damage taken x1.1, 17 s)
    (880219, 889200202), // Ironeye weakness burst (15 % max HP)
    (706110, 889200203), // Recluse Soulblood hit burst VFX (1 s)
    (880841, 889200301), // Scholar enemy stage 1-3: copies 889200301-303 share one spCategory, so a new stage replaces
    (880842, 889200302), //   the old one (the direct path removes the old stage first, which a client cannot do)
    (880843, 889200303),
];
const COOP_CARRIERS_PER_FRAME: usize = 16;
const COOP_NATIVE_LOG_LIMIT: u32 = 40;

#[derive(Clone, Copy)]
enum CoopNative {
    Hp(FieldInsHandle, i32),
    Sp(FieldInsHandle, i32),
}

static COOP_FORCE_NATIVE: LazyLock<bool> = LazyLock::new(|| revenant_cleanup::debug_flag("coop_native"));
static COOP_NATIVE_QUEUE: Mutex<Vec<CoopNative>> = Mutex::new(Vec::new());
static COOP_HP_CARRY: Mutex<Vec<(FieldInsHandle, i32)>> = Mutex::new(Vec::new());
static COOP_NATIVE_SPAWNING: AtomicBool = AtomicBool::new(false);
static COOP_NATIVE_LOGS: AtomicU32 = AtomicU32::new(0);

/// ChrSetEntry +0x9 chr_update_type (Local 0, Remote 4), read raw after checking the entry points back at `chr`.
fn chr_update_type_raw(chr: &ChrIns) -> Option<u8> {
    let entry = chr.chr_set_entry.as_ptr() as *const u8;
    if entry.is_null() {
        return None;
    }
    let back = unsafe { std::ptr::read_unaligned(entry as *const usize) };
    (back == chr as *const ChrIns as usize).then(|| unsafe { entry.add(9).read() })
}

/// Must hero logic reach `chr` through the native channel instead of writing its memory?
pub(crate) fn coop_chr_native(chr: &ChrIns) -> bool {
    *COOP_FORCE_NATIVE || (coop_in_session() && chr_update_type_raw(chr) != Some(0))
}

fn coop_native_log(text: String) {
    if COOP_NATIVE_LOGS.fetch_add(1, Ordering::Relaxed) < COOP_NATIVE_LOG_LIMIT {
        log_line(text);
    }
}

pub(crate) fn coop_queue_hp_damage(handle: FieldInsHandle, amount: i32) {
    if amount > 0 && !handle.is_empty() {
        if let Ok(mut queue) = COOP_NATIVE_QUEUE.lock() {
            queue.push(CoopNative::Hp(handle, amount));
        }
    }
}

/// false when `sp_effect` has no carrier (the caller keeps its own fallback).
pub(crate) fn coop_queue_speffect(handle: FieldInsHandle, sp_effect: i32) -> bool {
    if coop_carrier_for(sp_effect).is_none() || handle.is_empty() {
        return false;
    }
    if let Ok(mut queue) = COOP_NATIVE_QUEUE.lock() {
        queue.push(CoopNative::Sp(handle, sp_effect));
    }
    true
}

fn coop_carrier_for(sp_effect: i32) -> Option<i32> {
    COOP_CARRIERS.iter().find(|(sp, _)| *sp == sp_effect).map(|(_, bullet)| *bullet)
}

/// Up to two ladder rows (two significant digits) for `amount`, and what is left for the next frame.
fn coop_hp_ladder(amount: i32) -> (Vec<i32>, i32) {
    let mut rows = Vec::new();
    if amount <= 0 {
        return (rows, 0);
    }
    let mut rest = amount as i64;
    let mut k = 0u32;
    while k < COOP_HP_LADDER_MAX_EXP && 10i64.pow(k + 1) <= rest {
        k += 1;
    }
    for exp in [Some(k), k.checked_sub(1)].into_iter().flatten() {
        let unit = 10i64.pow(exp);
        let digit = (rest / unit).min(9);
        if digit > 0 {
            rows.push(COOP_HP_LADDER_BASE + 10 * exp as i32 + digit as i32);
            rest -= digit * unit;
        }
    }
    (rows, rest as i32)
}

/// Game thread, from coop_frame: spawn this frame's carriers (at most COOP_CARRIERS_PER_FRAME).
fn coop_flush_native(world_chr_man: &WorldChrMan) {
    let items: Vec<CoopNative> = COOP_NATIVE_QUEUE.lock().map(|mut q| q.drain(..).collect()).unwrap_or_default();
    let carry: Vec<(FieldInsHandle, i32)> = COOP_HP_CARRY.lock().map(|mut c| c.drain(..).collect()).unwrap_or_default();
    if items.is_empty() && carry.is_empty() {
        return;
    }
    let Some(player) = world_chr_man.main_player.as_ref() else { return };
    let owner = player.chr_ins.field_ins_handle;
    let Ok(manager) = (unsafe { CSBulletManager::instance_mut() }) else { return };

    let mut hp: Vec<(FieldInsHandle, i32)> = carry;
    let mut sps: Vec<(FieldInsHandle, i32)> = Vec::new();
    for item in items {
        match item {
            CoopNative::Hp(handle, amount) => match hp.iter_mut().find(|(h, _)| *h == handle) {
                Some((_, total)) => *total = total.saturating_add(amount),
                None => hp.push((handle, amount)),
            },
            CoopNative::Sp(handle, sp) => {
                if !sps.contains(&(handle, sp)) {
                    sps.push((handle, sp));
                }
            }
        }
    }

    let mut spawned = 0usize;
    let mut spawn = |target: &ChrIns, bullet: i32| -> bool {
        if spawned >= COOP_CARRIERS_PER_FRAME {
            return false;
        }
        let p = scholar_target_havok_position(target, 0.5);
        let data = BulletSpawnData::targeted(
            owner,
            target.field_ins_handle,
            -1,
            bullet,
            fromsoftware_shared::F32Vector4(p.0, p.1, p.2, 1.0),
        );
        COOP_NATIVE_SPAWNING.store(true, Ordering::Relaxed);
        let result = manager.spawn_bullet(&data);
        COOP_NATIVE_SPAWNING.store(false, Ordering::Relaxed);
        spawned += 1;
        if let Err(code) = result {
            coop_native_log(format!("[coop] carrier bullet {bullet} failed (code {code})"));
        }
        true
    };

    let mut leftover_hp = Vec::new();
    for (handle, amount) in hp {
        let Some(target) = world_chr_man.chr_ins_by_handle(&handle) else { continue };
        let (rows, rest) = coop_hp_ladder(amount);
        let mut sent = 0i64;
        let mut unsent = 0i32;
        for row in rows {
            let k = ((row - COOP_HP_LADDER_BASE) / 10) as u32;
            let d = (row - COOP_HP_LADDER_BASE) % 10;
            let value = d as i64 * 10i64.pow(k);
            if spawn(target, row) {
                sent += value;
            } else {
                unsent = unsent.saturating_add(value as i32);
            }
        }
        coop_native_log(format!("[coop] native HP damage {amount} -> carriers {sent} (carried {})", rest + unsent));
        if rest + unsent > 0 {
            leftover_hp.push((handle, rest + unsent));
        }
    }
    let mut leftover_sp = Vec::new();
    for (handle, sp) in sps {
        let (Some(target), Some(bullet)) = (world_chr_man.chr_ins_by_handle(&handle), coop_carrier_for(sp)) else {
            continue;
        };
        if spawn(target, bullet) {
            coop_native_log(format!("[coop] native SpEffect {sp} -> carrier {bullet}"));
        } else {
            leftover_sp.push(CoopNative::Sp(handle, sp));
        }
    }
    if let Ok(mut c) = COOP_HP_CARRY.lock() {
        c.extend(leftover_hp);
    }
    if !leftover_sp.is_empty() {
        if let Ok(mut q) = COOP_NATIVE_QUEUE.lock() {
            q.extend(leftover_sp);
        }
    }
}

#[cfg(test)]
mod coop_tests {
    use super::*;

    #[test]
    fn b68_session_states_and_bullet_window() {
        assert!(coop_in_session_state(3) && coop_in_session_state(6));
        assert!(!coop_in_session_state(0) && !coop_in_session_state(4) && !coop_in_session_state(7));
        assert!(coop_bullet_owner_is_local(Some(0)));
        assert!(coop_bullet_owner_is_local(Some(COOP_LOCAL_BULLET_WINDOW_US)));
        assert!(!coop_bullet_owner_is_local(Some(COOP_LOCAL_BULLET_WINDOW_US + 1)));
        assert!(!coop_bullet_owner_is_local(None));
    }

    #[test]
    fn b69_hp_ladder_two_digits_and_carry() {
        assert_eq!(coop_hp_ladder(0), (vec![], 0));
        assert_eq!(coop_hp_ladder(7), (vec![889200007], 0));
        assert_eq!(coop_hp_ladder(10), (vec![889200011], 0));
        assert_eq!(coop_hp_ladder(1234), (vec![889200031, 889200022], 34));
        assert_eq!(coop_hp_ladder(905), (vec![889200029], 5));
        assert_eq!(coop_hp_ladder(999_999), (vec![889200059, 889200049], 9_999));
        // above the ladder: 9e5 + 9e4 now, the rest later
        assert_eq!(coop_hp_ladder(2_000_000), (vec![889200059, 889200049], 1_010_000));
        assert_eq!(coop_carrier_for(880219), Some(889200202));
        assert_eq!(coop_carrier_for(880843), Some(889200303));
        assert_eq!(coop_carrier_for(880845), None);
        assert_eq!(coop_carrier_for(880865), None);
    }

    #[test]
    fn b69_debug_log_switch() {
        use crate::revenant_cleanup::{always_logged, ini_flag_from};
        let debug_log_enabled_from = |text: &str| ini_flag_from(text, "log");
        assert!(debug_log_enabled_from("; diagnostics\nlog=1\n"));
        assert!(debug_log_enabled_from("LOG = 1"));
        assert!(!debug_log_enabled_from("log=0"));
        assert!(!debug_log_enabled_from(";log=1"));
        assert!(!debug_log_enabled_from(""));
        assert!(crate::revenant_cleanup::ini_flag_from("log=0\ncoop_native=1", "coop_native"));
        assert!(crate::revenant_cleanup::ini_off_from("hud=0\nlog=1", "hud"));
        assert!(!crate::revenant_cleanup::ini_off_from("hud=1", "hud"));
        assert!(!crate::revenant_cleanup::ini_off_from(";hud=0", "hud"));
        assert!(always_logged("[nightfarer] throw source hook skipped: bytes at 0x42C748 differ (not ER 2.7.2.0?)"));
        assert!(always_logged("[init] damage hook failed: pattern not found"));
        assert!(!always_logged("[nightfarer] claw bullet 889900000 spawned (owner player)"));
    }

    #[test]
    fn b68_dispatch_match_consumes_the_newest_record() {
        let mut records = [(0usize, false, 0u64); 8];
        records[0] = (0x1000, true, 100);
        records[1] = (0x1000, false, 200);
        records[2] = (0x2000, true, 150);
        assert_eq!(coop_match_dispatch(&mut records, 0x1000, 250), Some(false));
        assert_eq!(coop_match_dispatch(&mut records, 0x1000, 250), Some(true));
        assert_eq!(coop_match_dispatch(&mut records, 0x1000, 250), None);
        // too old
        assert_eq!(coop_match_dispatch(&mut records, 0x2000, 150 + COOP_DISPATCH_MATCH_US + 1), None);
    }
}
