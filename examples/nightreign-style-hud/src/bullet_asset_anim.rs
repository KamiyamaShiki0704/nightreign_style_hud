// Bullet-spawned asset animation (Transplantation feat-nr-nightfarers-to-er, B45; static RE:
// Saved/mod-probe/feat-nr-nightfarers-to-er/20261119-raider-stele-re).
//
// NR Bullet has an extra field (+0x12C) with the animation the spawned asset plays (Raider's ultimate stele
// AEG302_000 rises with anim 0). ER's bullet asset spawn (0x39cc50) creates the asset through 0x6a6380 and drops the
// returned CSWorldGeomDynamicIns; when its model finishes loading, the setup plays geom+0x444 and then usually jumps
// that animation to its last frame (0x6bed60). Here:
//   S1 (after the call at 0x39cfa6): r14d = asset id, rax = the new geom. For ids in BULLET_ASSET_ANIMS the hook
//       calls 0x6be990(geom, anim, -1) (sets +0x444, plays now if the anim player already exists) and remembers geom.
//   S2 (0x6bed69, `mov rcx,[rcx+0x4C8]` in the skip-to-end function, rdi = geom): for a remembered geom rcx is
//       pointed at a zero block, so the anim player reads as null and the function returns: the setup's animation
//       keeps playing from frame 0 like NR.

const BULLET_ASSET_SPAWN_RET_RVA: usize = 0x39cfab;
const BULLET_ASSET_SPAWN_RET_BYTES: [u8; 5] = [0x90, 0x48, 0x8d, 0x45, 0x30];
const BULLET_ASSET_CALL_RVA: usize = 0x39cfa6;
const BULLET_ASSET_CALL_BYTES: [u8; 5] = [0xe8, 0xd5, 0x93, 0x30, 0x00];
const GEOM_SKIP_TO_END_RVA: usize = 0x6bed69;
const GEOM_SKIP_TO_END_BYTES: [u8; 7] = [0x48, 0x8b, 0x89, 0xc8, 0x04, 0x00, 0x00];
const GEOM_PLAY_ANIM_RVA: usize = 0x6be990;
const GEOM_PLAY_ANIM_BYTES: [u8; 10] = [0x48, 0x89, 0x74, 0x24, 0x20, 0x57, 0x48, 0x83, 0xec, 0x40];
const GEOM_DYNAMIC_VFT_RVA: usize = 0x2a89378;
/// (asset id = AEG model number * 1000 + index, animation): NR Bullet +0x12C values of the ported heroes.
const BULLET_ASSET_ANIMS: &[(u32, i32)] = &[(302000, 0)]; // Raider ultimate stele AEG302_000
const BULLET_ASSET_PENDING_SECS: f32 = 10.0;

static BULLET_ASSET_PENDING: Mutex<Vec<(usize, Instant)>> = Mutex::new(Vec::new());
static BULLET_ASSET_ZERO: [u64; 0x100] = [0; 0x100];
static BULLET_ASSET_IMAGE: AtomicUsize = AtomicUsize::new(0);
static BULLET_ASSET_LOGGED: AtomicU32 = AtomicU32::new(0);
/// build.md B88 diagnostics: Raider stele AEG302_000 spawns, read by state.rs when log=1. The duplicate per cast came
/// from two TAE bullet events (base 7200 and relic 7240 chains, both gates open with relics always on) and is fixed in
/// regulation; a jmp-to-ret hook on the creator call 0x39cfa6 crashed the game (2026-12-06 dump: rip in a heap page).
static RAIDER_STELE_SPAWNS: AtomicU32 = AtomicU32::new(0);
fn bullet_asset_spawn_hook(regs: *mut ilhook::x64::Registers) {
    let r = unsafe { &*regs };
    let asset = (r.r14 & 0xffff_ffff) as u32;
    let Some(&(_, anim)) = BULLET_ASSET_ANIMS.iter().find(|(id, _)| *id == asset) else { return };
    let image = BULLET_ASSET_IMAGE.load(Ordering::Relaxed);
    let geom = r.rax as usize;
    let vft = if geom != 0 { unsafe { std::ptr::read_unaligned(geom as *const usize) } } else { 0 };
    RAIDER_STELE_SPAWNS.fetch_add(1, Ordering::Relaxed);
    let n = BULLET_ASSET_LOGGED.fetch_add(1, Ordering::Relaxed);
    if geom == 0 || image == 0 || vft != image + GEOM_DYNAMIC_VFT_RVA {
        if n < 8 {
            log_line(format!("[nightfarer] bullet asset {asset}: geom {geom:x} vft rva {:x} (not animated)", vft.wrapping_sub(image)));
        }
        return;
    }
    let setup_done = unsafe { std::ptr::read_unaligned((geom + 0x432) as *const u8) } & 1 != 0;
    type PlayFn = unsafe extern "win64" fn(usize, i32, i32) -> usize;
    let play: PlayFn = unsafe { std::mem::transmute(image + GEOM_PLAY_ANIM_RVA) };
    unsafe { play(geom, anim, -1) };
    if let Ok(mut pending) = BULLET_ASSET_PENDING.try_lock() {
        let now = Instant::now();
        pending.retain(|(_, t)| (now - *t).as_secs_f32() < BULLET_ASSET_PENDING_SECS);
        if pending.len() < 32 {
            pending.push((geom, now));
        }
    }
    if n < 8 {
        log_line(format!("[nightfarer] bullet asset {asset}: geom {geom:x}, anim {anim} requested (model set up already: {setup_done})"));
    }
}

fn geom_skip_to_end_hook(regs: *mut ilhook::x64::Registers) {
    let r = unsafe { &mut *regs };
    let geom = r.rdi as usize;
    if geom == 0 {
        return;
    }
    let Ok(mut pending) = BULLET_ASSET_PENDING.try_lock() else { return };
    let Some(i) = pending.iter().position(|(g, _)| *g == geom) else { return };
    let (_, t) = pending.swap_remove(i);
    if (Instant::now() - t).as_secs_f32() >= BULLET_ASSET_PENDING_SECS {
        return;
    }
    // the next instruction reads [rcx+0x4C8]: a zero block makes the anim player null -> early return
    r.rcx = BULLET_ASSET_ZERO.as_ptr() as u64;
    if BULLET_ASSET_LOGGED.fetch_add(1, Ordering::Relaxed) < 16 {
        log_line(format!("[nightfarer] bullet asset geom {geom:x}: skip-to-end blocked, animation plays from frame 0"));
    }
}

fn install_bullet_asset_anim(image: usize, install: &dyn Fn(usize, &[u8], &str, Box<dyn Fn(*mut ilhook::x64::Registers) + Send + Sync>)) {
    let bytes = |rva: usize, n: usize| unsafe { std::slice::from_raw_parts((image + rva) as *const u8, n) }.to_vec();
    if bytes(BULLET_ASSET_CALL_RVA, 5) != BULLET_ASSET_CALL_BYTES || bytes(GEOM_PLAY_ANIM_RVA, 10) != GEOM_PLAY_ANIM_BYTES {
        log_line("[nightfarer] bullet asset animation skipped: code bytes differ");
        return;
    }
    BULLET_ASSET_IMAGE.store(image, Ordering::Relaxed);
    install(BULLET_ASSET_SPAWN_RET_RVA, &BULLET_ASSET_SPAWN_RET_BYTES, "bullet asset spawn (asset anim)", Box::new(bullet_asset_spawn_hook));
    install(GEOM_SKIP_TO_END_RVA, &GEOM_SKIP_TO_END_BYTES, "geom skip-to-end (asset anim)", Box::new(geom_skip_to_end_hook));
}
