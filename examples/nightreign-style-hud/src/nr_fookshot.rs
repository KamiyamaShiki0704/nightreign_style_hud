// Nightreign-native hookshot (FookShot) for Wylder (Transplantation feat-nr-nightfarers-to-er, B21).
//
// NR keeps the hookshot in an engine module (CS::CSChrHookshotModule) that the HKS only polls through
// env 411 (stop), 412 (hit type: 21 pull, 20 move to enemy, 11 move to asset, 1 move to point) and 413
// (distance to the caster, read by the hooked character), plus act 141's third argument (knockback rate
// for the pull). ER 2.7.2.0 has none of it (static RE: Saved/mod-probe/feat-nr-nightfarers-to-er/
// 20261118-nr-fookshot-re/README.md). This module reproduces the module's per-frame logic:
//   - TAE JumpTable 152 (aim) / 150 (grab, first frame commits) / 151 (pull) are seen at the player
//     JumpTable handler 0x427c31 (ER only executes JT 1..143, these are otherwise ignored);
//   - the aimed target comes from the existing Wylder aim (lock-on, reticle enemy, terrain point);
//   - the claw tip flies at 90 m/s (NR PlayerCommonParam+0x118); env 412 answers only after arrival;
//   - hit type: character -> 20 if heavy (NR marks 142 large models with SpEffect 700500; here by body
//     size, user 2026-11-18), else 21; terrain point -> 1;
//   - env 411: horizontal distance <= 2.0 m (NR +0xF4) or capsule contact;
//   - env 413: |caster - hooked| in cm; act 141 rate multiplies the knockback module (+0x10) for the call.
// env/act: GA's Scripts-Data-Exposer-FS calls the engine's env/act functions without going through the
// HKS singleton pointers (B22: a pointer swap saw no call), so the entries of env main 0x4213a0 and act
// main 0x421330 get a 5-byte jump to a stub allocated near the image. Only ids 411..413 / 141 reach Rust;
// every other id runs the displaced instructions and jumps back (or into an existing detour).

const HKS_ENV_ORIG_RVA: usize = 0x4213a0;
const HKS_ACT_ORIG_RVA: usize = 0x421330;
const LUA_TO_FLOAT_RVA: usize = 0xbffc30;
const LUA_TO_INT_RVA: usize = 0xbffc90;
static FOOKSHOT_ACT_SEEN: AtomicBool = AtomicBool::new(false);
/// ER 2.7.2.0 player JumpTable handler: [r15] = JT id, rsi = ChrIns, byte [rbp+0x40] = first frame.
const FOOKSHOT_JT_HOOK_RVA: usize = 0x427c31;
const FOOKSHOT_JT_HOOK_BYTES: [u8; 10] = [0x41, 0x8b, 0x07, 0xff, 0xc8, 0x3d, 0x8e, 0x00, 0x00, 0x00];

const FOOKSHOT_TIP_SPEED: f32 = 90.0;
const FOOKSHOT_ARRIVE_RADIUS: f32 = 2.0;
const FOOKSHOT_HEAVY_MIN_HEIGHT: f32 = 2.4;
const FOOKSHOT_HEAVY_MIN_RADIUS: f32 = 0.8;
const FOOKSHOT_RECORD_KEEP_SECS: f32 = 0.3;
const FOOKSHOT_HEAVY_MIN_AABB_HEIGHT: f32 = 3.2;
/// Player-side markers the HKS module reads when env 411/412 cannot reach the DLL: GA's
/// Scripts-Data-Exposer-FS answers unknown env ids itself (B24: neither the singleton pointer nor the
/// env main entry ever saw 411/412), while env(1116, SpEffect) passes through.
const SP_FOOKSHOT_PULL: i32 = 883124; // env 412 = 21
const SP_FOOKSHOT_MOVE_CHR: i32 = 883125; // env 412 = 20
const SP_FOOKSHOT_MOVE_POINT: i32 = 883126; // env 412 = 1 / 11
const SP_FOOKSHOT_STOP: i32 = 883129; // env 411
const DAMAGE_FLAG_PUSH: i32 = 8;
/// ER 2.7.2.0 knockback setup (0x450b20, called by act 141 at 0x40d8dd): `movss xmm6,[rbx+0x10]`, then
/// `mulss xmm6,[rax]`. NR's copy (0x453ce0) also multiplies by act 141's third argument; ER ignores it, and
/// GA's script extension never lets act 141 reach the env/act entry patch (B26 log), so the pull rate is
/// applied here by scaling the stack factor [rax] for the hooked enemy's knockback module (rbx).
const FOOKSHOT_KNOCKBACK_HOOK_RVA: usize = 0x450c56;
const FOOKSHOT_KNOCKBACK_HOOK_BYTES: [u8; 5] = [0xf3, 0x0f, 0x10, 0x73, 0x10];
static FOOKSHOT_PULL_CHR: AtomicUsize = AtomicUsize::new(0);
static FOOKSHOT_PULL_KB: AtomicUsize = AtomicUsize::new(0);
static FOOKSHOT_PULL_RATE: AtomicU32 = AtomicU32::new(0x3f80_0000);
static FOOKSHOT_PULL_LOGGED: AtomicBool = AtomicBool::new(false);

/// Disables the old SpEffect protocol (883120..883129) in state.rs while this module is active.
const NATIVE_FOOKSHOT: bool = true;

/// Continuation of act main (displaced instructions + jump back), called by the act 141 handler.
static NF_ACT_ORIG: AtomicUsize = AtomicUsize::new(0);
const ENV_MAIN_BYTES: [u8; 6] = [0x44, 0x8b, 0xc9, 0x4d, 0x85, 0xc0];
const ACT_MAIN_BYTES: [u8; 7] = [0x48, 0x83, 0xec, 0x28, 0x44, 0x8b, 0xc9];

/// Bits seen by the JT hook this frame: 1 = 150 grab, 2 = 151 pull, 4 = 152 aim; 8 = 150 first frame.
static FOOKSHOT_SEEN: AtomicU32 = AtomicU32::new(0);
static FOOKSHOT_HIT_TYPE: AtomicI32 = AtomicI32::new(0);
static FOOKSHOT_STOP: AtomicI32 = AtomicI32::new(0);

#[derive(Clone, Copy, Debug)]
enum FookShotTarget {
    Chr(FieldInsHandle),
    Point([f32; 3]),
}

/// The aimed target published by the Wylder aim each frame (state.rs).
static FOOKSHOT_AIM: Mutex<Option<FookShotTarget>> = Mutex::new(None);

struct FookShotRecord {
    target: FookShotTarget,
    tip: [f32; 3],
    arrived: bool,
    /// Heavy judgment frozen at commit (B26: a staggered soldier's bounds flipped 21 -> 20 mid-pull).
    heavy: bool,
}

struct FookShotState {
    current: Option<FookShotRecord>,
    prev_grab: bool,
    last_window: Option<Instant>,
    last_update: Option<Instant>,
    steering: bool,
    logged_type: i32,
}

static FOOKSHOT_STATE: Mutex<FookShotState> = Mutex::new(FookShotState {
    current: None,
    prev_grab: false,
    last_window: None,
    last_update: None,
    steering: false,
    logged_type: 0,
});

fn publish_fookshot_aim(target: Option<FookShotTarget>) {
    if let Ok(mut aim) = FOOKSHOT_AIM.lock() {
        *aim = target;
    }
}

fn install_native_fookshot(install: &dyn Fn(usize, &[u8], &str, Box<dyn Fn(*mut ilhook::x64::Registers) + Send + Sync>)) {
    install(FOOKSHOT_JT_HOOK_RVA, &FOOKSHOT_JT_HOOK_BYTES, "fookshot jumptable", Box::new(fookshot_jt_hook));
    install(FOOKSHOT_KNOCKBACK_HOOK_RVA, &FOOKSHOT_KNOCKBACK_HOOK_BYTES, "fookshot pull knockback", Box::new(fookshot_knockback_hook));
    install_nr_velocity(install);
    install_bullet_asset_anim(Program::current().image().as_ptr() as usize, install);
    install_duchess_vanish(Program::current().image().as_ptr() as usize);
}

/// 0x450c56 (before `movss xmm6,[rbx+0x10]; mulss xmm6,[rax]`): rbx = knockback module, esi = damage flag,
/// rax -> the stack factor. Scales the factor by the NR pull rate when the module belongs to the hooked
/// light enemy and its received attack is the claw pull (atkBehaviorId 16).
fn fookshot_knockback_hook(regs: *mut ilhook::x64::Registers) {
    let regs = unsafe { &*regs };
    let kb = FOOKSHOT_PULL_KB.load(Ordering::Relaxed);
    if kb == 0 || regs.rbx as usize != kb || regs.rax == 0 {
        return;
    }
    let chr = FOOKSHOT_PULL_CHR.load(Ordering::Relaxed);
    let read = |a: usize| -> usize { if a == 0 { 0 } else { unsafe { std::ptr::read_unaligned(a as *const usize) } } };
    let flags = read(read(chr + 0x190) + 8);
    if flags == 0 {
        return;
    }
    let (b1, b2) = unsafe { (std::ptr::read_unaligned((flags + 0x24) as *const u8), std::ptr::read_unaligned((flags + 0x25) as *const u8)) };
    if b1 != 16 && b2 != 16 {
        return;
    }
    let rate = f32::from_bits(FOOKSHOT_PULL_RATE.load(Ordering::Relaxed));
    if !rate.is_finite() || rate <= 0.0 {
        return;
    }
    let factor = regs.rax as *mut f32;
    let old = unsafe { std::ptr::read_unaligned(factor) };
    unsafe { std::ptr::write_unaligned(factor, old * rate) };
    if !FOOKSHOT_PULL_LOGGED.swap(true, Ordering::Relaxed) {
        let dist = unsafe { std::ptr::read_unaligned((kb + 0x10) as *const f32) };
        log_line(format!(
            "[nightfarer] claw pull knockback x{rate:.2} (flag {}, distance {dist:.2}, factor {old:.2})",
            regs.rsi as u32
        ));
    }
}

static FOOKSHOT_ENV_ACT_DONE: AtomicBool = AtomicBool::new(false);

/// Executable memory within +-2 GB of the game image (for rel32 jumps from the patched entries).
fn alloc_near_image(image: usize, size: usize) -> Option<usize> {
    use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
    for k in 1..0x7000usize {
        let addr = image.checked_sub(k * 0x10000)?;
        let p = unsafe { VirtualAlloc(Some(addr as *const std::ffi::c_void), size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) };
        if !p.is_null() {
            return Some(p as usize);
        }
    }
    None
}

/// Builds `filter + jump to handler`, then the continuation (displaced bytes + jump back, or a jump into an
/// existing E9 detour), writes it at `stub`, and returns the continuation address.
fn build_entry_stub(stub: usize, filter: &[u8], handler: usize, entry: usize, displaced: &[u8]) -> usize {
    let mut code = filter.to_vec();
    code.extend_from_slice(&[0x48, 0xB8]);
    code.extend_from_slice(&(handler as u64).to_le_bytes());
    code.extend_from_slice(&[0xFF, 0xE0]);
    let cont = stub + code.len();
    let resume = if displaced.first() == Some(&0xE9) {
        let rel = i32::from_le_bytes(displaced[1..5].try_into().unwrap());
        (entry as i64 + 5 + rel as i64) as u64
    } else {
        code.extend_from_slice(displaced);
        (entry + displaced.len()) as u64
    };
    code.extend_from_slice(&[0x48, 0xB8]);
    code.extend_from_slice(&resume.to_le_bytes());
    code.extend_from_slice(&[0xFF, 0xE0]);
    unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), stub as *mut u8, code.len()) };
    cont
}

/// Replaces the first `len` bytes of `entry` (16-byte aligned) with `jmp stub` + nops in one 8-byte store.
fn patch_entry_jump(entry: usize, stub: usize, len: usize) -> bool {
    use windows::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, VirtualProtect};
    let rel = stub as i64 - (entry as i64 + 5);
    if rel < i32::MIN as i64 || rel > i32::MAX as i64 || entry % 8 != 0 {
        return false;
    }
    let mut bytes = unsafe { std::ptr::read_unaligned(entry as *const [u8; 8]) };
    bytes[0] = 0xE9;
    bytes[1..5].copy_from_slice(&(rel as i32).to_le_bytes());
    for b in bytes.iter_mut().take(len).skip(5) {
        *b = 0x90;
    }
    let mut old = PAGE_PROTECTION_FLAGS(0);
    if unsafe { VirtualProtect(entry as *const std::ffi::c_void, 8, PAGE_EXECUTE_READWRITE, &mut old) }.is_err() {
        return false;
    }
    unsafe { std::ptr::write_volatile(entry as *mut u64, u64::from_le_bytes(bytes)) };
    let mut restored = PAGE_PROTECTION_FLAGS(0);
    let _ = unsafe { VirtualProtect(entry as *const std::ffi::c_void, 8, old, &mut restored) };
    true
}

/// Installs the env/act entry jumps once (per process).
fn ensure_fookshot_env_act() {
    if FOOKSHOT_ENV_ACT_DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    let image = Program::current().image().as_ptr() as usize;
    let env = image + HKS_ENV_ORIG_RVA;
    let act = image + HKS_ACT_ORIG_RVA;
    let env_now = unsafe { std::ptr::read_unaligned(env as *const [u8; 8]) };
    let act_now = unsafe { std::ptr::read_unaligned(act as *const [u8; 8]) };
    log_line(format!("[nightfarer] fookshot env main bytes {env_now:02x?}, act main bytes {act_now:02x?}"));
    let env_displaced: Vec<u8> = if env_now[..6] == ENV_MAIN_BYTES { ENV_MAIN_BYTES.to_vec() } else if env_now[0] == 0xE9 { env_now[..5].to_vec() } else {
        log_line("[nightfarer] fookshot env main: unexpected bytes, not patched");
        return;
    };
    let act_displaced: Vec<u8> = if act_now[..7] == ACT_MAIN_BYTES { ACT_MAIN_BYTES.to_vec() } else if act_now[0] == 0xE9 { act_now[..5].to_vec() } else {
        log_line("[nightfarer] fookshot act main: unexpected bytes, not patched");
        return;
    };
    let Some(mem) = alloc_near_image(image, 0x1000) else {
        log_line("[nightfarer] fookshot env/act: no memory near the image");
        return;
    };
    // env: ids 411..413 -> Rust
    let env_filter = [
        0x81, 0xF9, 0x9B, 0x01, 0x00, 0x00, // cmp ecx, 411
        0x72, 0x14, // jb cont (+20)
        0x81, 0xF9, 0x9D, 0x01, 0x00, 0x00, // cmp ecx, 413
        0x77, 0x0C, // ja cont (+12)
    ];
    build_entry_stub(mem, &env_filter, nf_env_fookshot as *const () as usize, env, &env_displaced);
    // act: id 141 -> Rust
    let act_stub = mem + 0x80;
    let act_filter = [
        0x81, 0xF9, 0x8D, 0x00, 0x00, 0x00, // cmp ecx, 141
        0x75, 0x0C, // jne cont (+12)
    ];
    let act_cont = build_entry_stub(act_stub, &act_filter, nf_act_fookshot as *const () as usize, act, &act_displaced);
    NF_ACT_ORIG.store(act_cont, Ordering::Relaxed);
    let env_ok = patch_entry_jump(env, mem, env_displaced.len());
    let act_ok = patch_entry_jump(act, act_stub, act_displaced.len());
    log_line(format!("[nightfarer] fookshot env 411-413 entry patch {env_ok}, act 141 entry patch {act_ok}"));
}

fn fookshot_jt_hook(regs: *mut ilhook::x64::Registers) {
    let regs = unsafe { &*regs };
    let player = NIGHTFARER_PLAYER_CHR.load(Ordering::Relaxed) as u64;
    if player == 0 || regs.rsi != player || regs.r15 == 0 {
        return;
    }
    let id = unsafe { std::ptr::read_unaligned(regs.r15 as *const u32) };
    let bit = match id {
        150 => 1,
        151 => 2,
        152 => 4,
        _ => return,
    };
    let first = id == 150 && unsafe { std::ptr::read_unaligned((regs.rbp + 0x40) as *const u8) } != 0;
    FOOKSHOT_SEEN.fetch_or(bit | if first { 8 } else { 0 }, Ordering::Relaxed);
}

fn chr_position(chr: &ChrIns) -> [f32; 3] {
    let p = chr.modules.as_ref().physics.as_ref().position;
    [p.0, p.1, p.2]
}

fn fookshot_target_point(world_chr_man: &WorldChrMan, target: FookShotTarget) -> Option<[f32; 3]> {
    match target {
        FookShotTarget::Chr(handle) => world_chr_man.chr_ins_by_handle(&handle).map(|chr| {
            let p = hookshot_lock_world_point(chr);
            [p.0, p.1, p.2]
        }),
        FookShotTarget::Point(p) => Some(p),
    }
}

/// Body size used for the heavy test: (capsule height, capsule radius, model AABB height, AABB width).
/// ER keeps the movement capsule of many large enemies small for navigation, so the model bounds count too.
fn fookshot_body_size(chr: &ChrIns) -> (f32, f32, f32, f32) {
    let physics = chr.modules.as_ref().physics.as_ref();
    let height = physics.chr_hit_height.max(physics.hit_height);
    let radius = physics.chr_hit_radius.max(physics.hit_radius);
    let aabb = chr.chr_model_ins.as_ref().model_ins.model_item.location_aabb_exporter.as_ref().aabb;
    let aabb_height = aabb.max.1 - aabb.min.1;
    let aabb_width = (aabb.max.0 - aabb.min.0).max(aabb.max.2 - aabb.min.2);
    (height, radius, aabb_height, aabb_width)
}

include!("nr_large_models.rs");

/// Where the heavy judgment came from: NR model list, or the body-size fallback for models NR lacks.
fn fookshot_heavy_source(chr: &ChrIns) -> (bool, &'static str) {
    let model = chr.character_id;
    if NR_LARGE_MODELS.binary_search(&model).is_ok() {
        return (true, "NR list");
    }
    if NR_NOT_LARGE_MODELS.binary_search(&model).is_ok() {
        return (false, "NR list");
    }
    (fookshot_is_heavy_by_size(chr), "size")
}

fn fookshot_is_heavy(chr: &ChrIns) -> bool {
    fookshot_heavy_source(chr).0
}

fn fookshot_is_heavy_by_size(chr: &ChrIns) -> bool {
    // model width is not used: long weapons widen the bounds of ordinary soldiers (B24: 1.9 m soldier, 3.2 m wide)
    let (height, radius, aabb_height, _) = fookshot_body_size(chr);
    height > FOOKSHOT_HEAVY_MIN_HEIGHT
        || radius > FOOKSHOT_HEAVY_MIN_RADIUS
        || (aabb_height.is_finite() && aabb_height < 100.0 && aabb_height > FOOKSHOT_HEAVY_MIN_AABB_HEIGHT)
}

/// Diagnostic (B46): edges of player SpEffects whose effect is being checked in game
/// (703500 = Duchess concealment, stateInfo 332 for the forget rule; B89: 705000/705010/705011 = Revenant ultimate
/// immortality for allies / self / its 3 s tail, reported as not visible and not protecting in game).
const NF_EDGE_SPEFFECTS: [i32; 4] = [703_500, 705_000, 705_010, 705_011];
static NF_EDGE_STATE: [AtomicBool; 4] = [AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false)];
static NF_EDGE_T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn log_player_speffect_edges(player: &PlayerIns) {
    for (i, id) in NF_EDGE_SPEFFECTS.iter().enumerate() {
        let on = chr_has_speffect(&player.chr_ins, *id);
        if NF_EDGE_STATE[i].swap(on, Ordering::Relaxed) != on {
            let t = NF_EDGE_T0.get_or_init(Instant::now).elapsed().as_secs_f32();
            log_line(format!("[nightfarer] player SpEffect {id} {} at {t:.2} s", if on { "on" } else { "off" }));
        }
    }
}

/// Diagnostic (B40): current hero skill/ultimate animation transitions with play time and the SpEffects that gate
/// their bullets (7010001 = stateInfo 2004 for the Guardian skill bullets, 100285 = early-release window).
static NF_ANIM_TRACK: Mutex<Option<(i32, Instant)>> = Mutex::new(None);

fn log_nightfarer_anim_transitions(player: &PlayerIns) {
    let time_act = player.chr_ins.modules.as_ref().time_act.as_ref();
    let n = time_act.anim_queue.len();
    if n == 0 {
        return;
    }
    let id = time_act.anim_queue[time_act.read_idx as usize % n].anim_id;
    let local = id % 1_000_000;
    let tracked = id > 0 && (500_000..700_000).contains(&local);
    let Ok(mut st) = NF_ANIM_TRACK.lock() else { return };
    if st.is_some_and(|(prev, _)| prev == id) {
        return;
    }
    let now = Instant::now();
    if let Some((prev, t0)) = *st {
        log_line(format!("[nightfarer] anim {prev} -> {id} after {:.3} s", (now - t0).as_secs_f32()));
    }
    if tracked {
        let chr = &player.chr_ins;
        log_line(format!(
            "[nightfarer] anim {id} start: sp7010001 {} sp100285 {} sp880011 {} sp701505 {}",
            chr_has_speffect(chr, 7_010_001),
            chr_has_speffect(chr, 100_285),
            chr_has_speffect(chr, 880_011),
            chr_has_speffect(chr, 701_505)
        ));
        *st = Some((id, now));
    } else {
        *st = None;
    }
}

/// Diagnostic (B31): full animation IDs the time-act module queues for the hero skill/ultimate range
/// (x500000-x699999), once per distinct ID. Shows which TAE category the behavior resolves to
/// (500000 = a000 entry, 900500000 = a900 entry).
static NF_ANIM_IDS_LOGGED: Mutex<Vec<i32>> = Mutex::new(Vec::new());

fn log_nightfarer_anim_ids(player: &PlayerIns) {
    let time_act = player.chr_ins.modules.as_ref().time_act.as_ref();
    let Ok(mut seen) = NF_ANIM_IDS_LOGGED.lock() else { return };
    for (i, a) in time_act.anim_queue.iter().enumerate() {
        let id = a.anim_id;
        let local = id % 1_000_000;
        if id <= 0 || !((500_000..700_000).contains(&local) || (202_050..202_080).contains(&local)) || seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let queue: Vec<i32> = time_act.anim_queue.iter().map(|x| x.anim_id).collect();
        log_line(format!(
            "[nightfarer] time act anim {id} (slot {i}, read {} write {}, queue {queue:?})",
            time_act.read_idx, time_act.write_idx
        ));
    }
}

/// Per frame before behavior (main thread): the CSChrHookshotModule update.
fn update_native_fookshot(world_chr_man: &mut WorldChrMan) {
    ensure_fookshot_env_act();
    log_hks_traces(world_chr_man);
    install_claw_tip_override();
    if let Some(player) = world_chr_man.main_player.as_ref() {
        publish_claw_tip_keys(player);
        install_claw_chain(player);
        publish_nr_velocity_player(player);
        if crate::revenant_cleanup::log_enabled() {
            log_air_ult_timeline(player);
            log_nightfarer_anim_ids(player);
            log_nightfarer_anim_transitions(player);
            log_player_speffect_edges(player);
        }
    }
    update_blinkstake(world_chr_man);
    let Ok(mut st) = FOOKSHOT_STATE.lock() else { return };
    let now = Instant::now();
    let dt = st.last_update.map(|t| (now - t).as_secs_f32().clamp(0.0, 0.1)).unwrap_or(0.0);
    st.last_update = Some(now);
    let seen = FOOKSHOT_SEEN.swap(0, Ordering::Relaxed);
    let (grab, pull, first) = (seen & 1 != 0, seen & 2 != 0, seen & 8 != 0);
    if seen & 7 != 0 {
        st.last_window = Some(now);
    }
    let Some(player) = world_chr_man.main_player.as_ref() else { return };
    let player_pos = chr_position(&player.chr_ins);

    // JT150 first frame: commit the aimed target (NR 0x4469e0)
    if grab && (first || !st.prev_grab) {
        let aim = FOOKSHOT_AIM.lock().ok().and_then(|a| *a);
        let start = claw_tip_anim_position().unwrap_or([player_pos[0], player_pos[1] + 1.3, player_pos[2]]);
        st.current = aim.map(|target| {
            let heavy = match target {
                FookShotTarget::Chr(handle) => world_chr_man.chr_ins_by_handle(&handle).is_some_and(fookshot_is_heavy),
                FookShotTarget::Point(_) => false,
            };
            FookShotRecord { target, tip: start, arrived: false, heavy }
        });
        CLAW_TIP_LOGGED.store(false, Ordering::Relaxed);
        FOOKSHOT_PULL_LOGGED.store(false, Ordering::Relaxed);
        st.logged_type = 0;
        let detail = match aim {
            Some(FookShotTarget::Chr(handle)) => world_chr_man.chr_ins_by_handle(&handle).map(|chr| {
                let (h, r, ah, aw) = fookshot_body_size(chr);
                let p = chr_position(chr);
                let d = ((p[0] - player_pos[0]).powi(2) + (p[2] - player_pos[2]).powi(2)).sqrt();
                let (heavy, source) = fookshot_heavy_source(chr);
                format!("enemy c{:04} at {d:.1} m, capsule h {h:.2} r {r:.2}, model h {ah:.2} w {aw:.2}, heavy {heavy} ({source})", chr.character_id)
            }).unwrap_or_else(|| "enemy (gone)".into()),
            Some(FookShotTarget::Point(p)) => {
                let d = ((p[0] - player_pos[0]).powi(2) + (p[2] - player_pos[2]).powi(2)).sqrt();
                format!("point at {d:.1} m horizontal, {:.1} m up", p[1] - player_pos[1])
            }
            None => "no target".into(),
        };
        log_line(format!("[nightfarer] fookshot commit: {detail}"));
    }
    st.prev_grab = grab;

    // claw tip flight (NR wire control modifier 0xc8b270)
    if let Some(target) = st.current.as_ref().map(|r| r.target) {
        if let Some(point) = fookshot_target_point(world_chr_man, target) {
            let rec = st.current.as_mut().unwrap();
            if pull || rec.arrived {
                rec.tip = point;
            } else if grab {
                let d = [point[0] - rec.tip[0], point[1] - rec.tip[1], point[2] - rec.tip[2]];
                let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                let step = FOOKSHOT_TIP_SPEED * dt;
                if !dist.is_finite() || dist <= step {
                    rec.tip = point;
                    rec.arrived = true;
                } else {
                    let k = step / dist;
                    rec.tip = [rec.tip[0] + d[0] * k, rec.tip[1] + d[1] * k, rec.tip[2] + d[2] * k];
                }
            }
        } else {
            st.current = None; // target gone
        }
    }

    let tip = if grab || pull { st.current.as_ref().map(|r| r.tip) } else { None };
    set_claw_tip(tip);
    // the chain stays on the record across short gaps between the grab and pull windows
    let chain_hold = st.last_window.is_some_and(|t| (now - t).as_secs_f32() < CLAW_CHAIN_GAP_SECS);
    update_claw_chain(dt, tip.or_else(|| if chain_hold { st.current.as_ref().map(|r| r.tip) } else { None }));

    // env 412 / 411
    let mut hit_type = 0;
    let mut stop = 0;
    let mut steer: Option<(HavokPosition, bool, bool)> = None;
    if let Some(rec) = st.current.as_ref() {
        if rec.arrived {
            hit_type = match rec.target {
                FookShotTarget::Chr(handle) => match world_chr_man.chr_ins_by_handle(&handle) {
                    Some(_) if rec.heavy => 20,
                    Some(_) => 21,
                    None => 0,
                },
                FookShotTarget::Point(_) => 1,
            };
            let p = rec.tip;
            let horizontal = ((p[0] - player_pos[0]).powi(2) + (p[2] - player_pos[2]).powi(2)).sqrt();
            let touching = match rec.target {
                FookShotTarget::Chr(handle) => world_chr_man.chr_ins_by_handle(&handle).is_some_and(|chr| {
                    match (wylder_hookshot_chr_capsule(&player.chr_ins), wylder_hookshot_chr_capsule(chr)) {
                        (Some(a), Some(b)) => wylder_hookshot_capsules_touch(
                            scholar_chr_physics_position(&player.chr_ins), a, scholar_chr_physics_position(chr), b),
                        _ => false,
                    }
                }),
                FookShotTarget::Point(_) => false,
            };
            if horizontal <= FOOKSHOT_ARRIVE_RADIUS || touching {
                stop = 1;
                if FOOKSHOT_STOP.load(Ordering::Relaxed) == 0 {
                    log_line(format!("[nightfarer] fookshot env411 = 1 (horizontal {horizontal:.2} m, touching {touching})"));
                }
            }
            if pull && hit_type != 21 && hit_type != 0 {
                let w = player.chr_ins.modules.as_ref().physics.as_ref().position.3;
                let ground = crate::nightfarer_input::current_anim(player).0 % 1_000_000 == HOOKSHOT_GROUND_MOVE_ANIM;
                steer = Some((HavokPosition(p[0], p[1], p[2], w), matches!(rec.target, FookShotTarget::Chr(_)), ground));
            }
        }
    }
    if hit_type != st.logged_type {
        st.logged_type = hit_type;
        if hit_type != 0 {
            log_line(format!("[nightfarer] fookshot env412 = {hit_type}"));
        }
    }
    FOOKSHOT_HIT_TYPE.store(hit_type, Ordering::Relaxed);
    FOOKSHOT_STOP.store(stop, Ordering::Relaxed);

    // claw pull knockback target (NR CalculateKnockbackRate: (distance_cm - 250) / 300, at least 0.5)
    let mut pull_chr = 0usize;
    let mut pull_rate = 1.0f32;
    if let Some(rec) = st.current.as_ref().filter(|r| !r.heavy) {
        if let FookShotTarget::Chr(handle) = rec.target {
            if let Some(chr) = world_chr_man.chr_ins_by_handle(&handle).filter(|chr| !coop_chr_native(chr)) {
                let p = chr_position(chr);
                let d_cm = ((p[0] - player_pos[0]).powi(2) + (p[1] - player_pos[1]).powi(2) + (p[2] - player_pos[2]).powi(2)).sqrt() * 100.0;
                if d_cm.is_finite() {
                    pull_chr = chr as *const ChrIns as usize;
                    pull_rate = ((d_cm - 250.0) / 300.0).max(0.5);
                }
            }
        }
    }
    let pull_kb = if pull_chr != 0 {
        let modules = unsafe { std::ptr::read_unaligned((pull_chr + 0x190) as *const usize) };
        if modules != 0 { unsafe { std::ptr::read_unaligned((modules + 0xA8) as *const usize) } } else { 0 }
    } else {
        0
    };
    FOOKSHOT_PULL_CHR.store(pull_chr, Ordering::Relaxed);
    FOOKSHOT_PULL_RATE.store(pull_rate.to_bits(), Ordering::Relaxed);
    FOOKSHOT_PULL_KB.store(pull_kb, Ordering::Relaxed);

    let markers = [
        (SP_FOOKSHOT_PULL, hit_type == 21),
        (SP_FOOKSHOT_MOVE_CHR, hit_type == 20),
        (SP_FOOKSHOT_MOVE_POINT, hit_type == 1 || hit_type == 11),
        (SP_FOOKSHOT_STOP, stop != 0),
    ];

    let physics = player.chr_ins.modules.as_ref().physics.as_ref() as *const _ as usize;
    if let Some(player) = world_chr_man.main_player.as_mut() {
        for (sp, want) in markers {
            let has = chr_has_speffect(&player.chr_ins, sp);
            if want && !has {
                player.chr_ins.apply_speffect(sp, true);
            } else if !want && has {
                player.chr_ins.remove_speffect(sp);
            }
        }
    }

    // movement toward the target until J (708 yaw/pitch) is ported: steer the root motion
    match steer {
        Some((dest, enemy, ground)) => {
            set_hookshot_steer(Some(hookshot_steer_for(physics, dest, enemy, ground)));
            st.steering = true;
        }
        None if st.steering => {
            set_hookshot_steer(None);
            st.steering = false;
        }
        None => {}
    }

    // all windows over: retract and clear the record
    if st.current.is_some() && st.last_window.is_some_and(|t| (now - t).as_secs_f32() > FOOKSHOT_RECORD_KEEP_SECS) {
        st.current = None;
        FOOKSHOT_HIT_TYPE.store(0, Ordering::Relaxed);
        FOOKSHOT_STOP.store(0, Ordering::Relaxed);
        FOOKSHOT_PULL_KB.store(0, Ordering::Relaxed);
    }
}

static FOOKSHOT_ENV_SEEN: [AtomicI32; 3] = [AtomicI32::new(-1), AtomicI32::new(-1), AtomicI32::new(-1)];
static FOOKSHOT_ENV_OTHER_LOGGED: AtomicBool = AtomicBool::new(false);

#[unsafe(no_mangle)]
extern "win64" fn nf_env_fookshot(id: u32, lua: usize, chr: usize) -> i64 {
    hook_perf!("hks env 411-413");
    let value = nf_env_fookshot_value(id, lua, chr);
    let player = NIGHTFARER_PLAYER_CHR.load(Ordering::Relaxed);
    if (id == 411 || id == 412) && chr == player && player != 0 {
        let slot = &FOOKSHOT_ENV_SEEN[(id - 411) as usize];
        if slot.swap(value as i32, Ordering::Relaxed) != value as i32 {
            log_line(format!("[nightfarer] HKS read env({id}) = {value}"));
        }
    } else if (id == 411 || id == 412) && !FOOKSHOT_ENV_OTHER_LOGGED.swap(true, Ordering::Relaxed) {
        log_line(format!("[nightfarer] env({id}) queried for chr {chr:#x} (player {player:#x})"));
    }
    value
}

fn nf_env_fookshot_value(id: u32, _lua: usize, chr: usize) -> i64 {
    let player = NIGHTFARER_PLAYER_CHR.load(Ordering::Relaxed);
    match id {
        411 if chr == player && player != 0 => i64::from(FOOKSHOT_STOP.load(Ordering::Relaxed) != 0),
        412 if chr == player && player != 0 => i64::from(FOOKSHOT_HIT_TYPE.load(Ordering::Relaxed)),
        413 if chr != 0 && player != 0 && chr != player => {
            let a = chr_position(unsafe { &*(player as *const ChrIns) });
            let b = chr_position(unsafe { &*(chr as *const ChrIns) });
            let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
            if d.is_finite() { (d * 100.0) as i64 } else { 0 }
        }
        _ => 0,
    }
}

#[unsafe(no_mangle)]
extern "win64" fn nf_act_fookshot(id: u32, lua: usize, chr: usize) -> i64 {
    hook_perf!("hks act 141");
    let orig: extern "win64" fn(u32, usize, usize) -> i64 = unsafe { std::mem::transmute(NF_ACT_ORIG.load(Ordering::Relaxed)) };
    let image = Program::current().image().as_ptr() as usize;
    let to_float: extern "win64" fn(usize, i32, f32) -> f32 = unsafe { std::mem::transmute(image + LUA_TO_FLOAT_RVA) };
    let to_int: extern "win64" fn(usize, i32) -> i32 = unsafe { std::mem::transmute(image + LUA_TO_INT_RVA) };
    // Lua third argument (NR act 141 knockback rate). The claw pull rate itself is applied at the knockback
    // setup hook (fookshot_knockback_hook): GA's script extension keeps act 141 from reaching this entry.
    let rate = to_float(lua, 3, 1.0);
    let _ = (to_int, DAMAGE_FLAG_PUSH);
    if !FOOKSHOT_ACT_SEEN.swap(true, Ordering::Relaxed) {
        log_line("[nightfarer] act 141 reaches the DLL");
    }
    if chr != 0 && rate.is_finite() && rate > 0.0 && (rate - 1.0).abs() > 1e-4 {
        let modules = unsafe { std::ptr::read_unaligned((chr + 0x190) as *const usize) };
        let knockback = if modules != 0 { unsafe { std::ptr::read_unaligned((modules + 0xA8) as *const usize) } } else { 0 };
        if knockback != 0 {
            let field = (knockback + 0x10) as *mut f32;
            let old = unsafe { std::ptr::read_unaligned(field) };
            unsafe { std::ptr::write_unaligned(field, old * rate) };
            let result = orig(id, lua, chr);
            unsafe { std::ptr::write_unaligned(field, old) };
            return result;
        }
    }
    orig(id, lua, chr)
}
