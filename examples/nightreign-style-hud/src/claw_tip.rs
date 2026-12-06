// Claw tip dummy for the Nightreign-native hookshot (Transplantation feat-nr-nightfarers-to-er, B26).
//
// NR attaches the claw hit/pull attacks (dummy 5100 = claw model dummy 100) to the tip of the chain that its
// wire modifier stretches to the target. ER computes every dummy world matrix on demand through the four
// matrix vfuncs of CSFD4LocationDmypolySpace (static RE: Saved/.../20261118-claw-tip-dummy-re). The four
// vftable slots at .rdata 0x2b774d8..0x2b774f0 are swapped for wrappers that call the original and, for the
// local player's claw-model dummy 100 record while a hookshot record is active, replace the translation with
// the simulated tip. Attacks sweep from the previous to the current position, so a tip that starts where the
// animation holds dummy 100 and flies at 90 m/s hits along its path like NR.

const DMYPOLY_SPACE_VFT_SLOTS_RVA: usize = 0x2b774d8;
const DMYPOLY_SPACE_VFT_EXPECTED: [usize; 4] = [0xb69ac0, 0xb69c90, 0xb69c10, 0xb69d10];
const CLAW_TIP_DUMMY: u32 = 100;
const CLAW_TIP_BONE: i32 = 75;

static DMYPOLY_SPACE_ORIG: [AtomicUsize; 4] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];
static CLAW_TIP_ACTIVE: AtomicBool = AtomicBool::new(false);
static CLAW_TIP_REC: AtomicUsize = AtomicUsize::new(0);
static CLAW_TIP_BONE_ENT: AtomicUsize = AtomicUsize::new(0);
static CLAW_TIP_POS: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
/// Last animated (original) world position of dummy 100: the starting point of the tip flight.
static CLAW_TIP_ANIM: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
static CLAW_TIP_ANIM_SEEN: AtomicBool = AtomicBool::new(false);
static CLAW_TIP_LOGGED: AtomicBool = AtomicBool::new(false);
static CLAW_TIP_INSTALLED: AtomicBool = AtomicBool::new(false);

type DmypolySpaceFn = unsafe extern "win64" fn(usize, *mut f32, usize) -> u32;

/// slot 0/2 = Mtx43 (translation in .w of rows 0..2), 1/3 = Mtx44 (translation at +0x30).
unsafe fn dmypoly_space_wrap(slot: usize, this: usize, out: *mut f32, rec: usize) -> u32 {
    hook_perf!("dummy space (claw tip)");
    let orig: DmypolySpaceFn = unsafe { std::mem::transmute(DMYPOLY_SPACE_ORIG[slot].load(Ordering::Relaxed)) };
    let ret = unsafe { orig(this, out, rec) };
    if ret == 0 || rec == 0 || out.is_null() || rec != CLAW_TIP_REC.load(Ordering::Relaxed) {
        return ret;
    }
    if unsafe { std::ptr::read_unaligned((this + 8) as *const usize) } != CLAW_TIP_BONE_ENT.load(Ordering::Relaxed) {
        return ret;
    }
    let idx: [usize; 3] = if slot % 2 == 1 { [12, 13, 14] } else { [3, 7, 11] };
    for (i, k) in idx.iter().enumerate() {
        CLAW_TIP_ANIM[i].store(unsafe { *out.add(*k) }.to_bits(), Ordering::Relaxed);
    }
    CLAW_TIP_ANIM_SEEN.store(true, Ordering::Relaxed);
    claw_chain_observe_dummy(
        CLAW_TIP_BONE_ENT.load(Ordering::Relaxed),
        [0, 1, 2].map(|i| f32::from_bits(CLAW_TIP_ANIM[i].load(Ordering::Relaxed))),
    );
    if CLAW_TIP_ACTIVE.load(Ordering::Relaxed) {
        let tip = [0, 1, 2].map(|i| f32::from_bits(CLAW_TIP_POS[i].load(Ordering::Relaxed)));
        if !CLAW_TIP_LOGGED.swap(true, Ordering::Relaxed) {
            let anim = idx.map(|k| unsafe { *out.add(k) });
            log_line(format!(
                "[nightfarer] claw tip dummy override: anim ({:.2},{:.2},{:.2}) -> tip ({:.2},{:.2},{:.2})",
                anim[0], anim[1], anim[2], tip[0], tip[1], tip[2]
            ));
        }
        for (i, k) in idx.iter().enumerate() {
            unsafe { *out.add(*k) = tip[i] };
        }
    }
    ret
}

unsafe extern "win64" fn dmypoly_space_m43(this: usize, out: *mut f32, rec: usize) -> u32 {
    unsafe { dmypoly_space_wrap(0, this, out, rec) }
}
unsafe extern "win64" fn dmypoly_space_m44(this: usize, out: *mut f32, rec: usize) -> u32 {
    unsafe { dmypoly_space_wrap(1, this, out, rec) }
}
unsafe extern "win64" fn dmypoly_space_m43o(this: usize, out: *mut f32, rec: usize) -> u32 {
    unsafe { dmypoly_space_wrap(2, this, out, rec) }
}
unsafe extern "win64" fn dmypoly_space_m44o(this: usize, out: *mut f32, rec: usize) -> u32 {
    unsafe { dmypoly_space_wrap(3, this, out, rec) }
}

fn install_claw_tip_override() {
    if CLAW_TIP_INSTALLED.swap(true, Ordering::Relaxed) {
        return;
    }
    use windows::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};
    let image = Program::current().image().as_ptr() as usize;
    let slots = (image + DMYPOLY_SPACE_VFT_SLOTS_RVA) as *mut usize;
    let current: Vec<usize> = (0..4).map(|i| unsafe { std::ptr::read_unaligned(slots.add(i)) }).collect();
    if current.iter().zip(DMYPOLY_SPACE_VFT_EXPECTED).any(|(c, e)| *c != image + e) {
        let rvas: Vec<usize> = current.iter().map(|c| c.wrapping_sub(image)).collect();
        log_line(format!("[nightfarer] claw tip override skipped: vftable slots {rvas:x?}"));
        return;
    }
    for (i, c) in current.iter().enumerate() {
        DMYPOLY_SPACE_ORIG[i].store(*c, Ordering::Relaxed);
    }
    let wrappers: [usize; 4] = [
        dmypoly_space_m43 as *const () as usize,
        dmypoly_space_m44 as *const () as usize,
        dmypoly_space_m43o as *const () as usize,
        dmypoly_space_m44o as *const () as usize,
    ];
    let mut old = PAGE_PROTECTION_FLAGS(0);
    if unsafe { VirtualProtect(slots as *const std::ffi::c_void, 32, PAGE_READWRITE, &mut old) }.is_err() {
        log_line("[nightfarer] claw tip override: VirtualProtect failed");
        return;
    }
    for (i, w) in wrappers.iter().enumerate() {
        unsafe { std::ptr::write_volatile(slots.add(i), *w) };
    }
    let mut restored = PAGE_PROTECTION_FLAGS(0);
    let _ = unsafe { VirtualProtect(slots as *const std::ffi::c_void, 32, old, &mut restored) };
    log_line("[nightfarer] claw tip dummy override installed (DmypolySpace vftable)");
}

/// Per frame (main thread): the local player's claw-model dummy 100 record and bone entity.
fn publish_claw_tip_keys(player: &PlayerIns) {
    let read = |a: usize| -> usize { if a == 0 { 0 } else { unsafe { std::ptr::read_unaligned(a as *const usize) } } };
    let base = player as *const PlayerIns as usize;
    let ins_mgr = read(base + PLAYER_MODEL_INS_OFFSET);
    let model = if ins_mgr != 0 { read(ins_mgr + 0x28 + 15 * 8) } else { 0 };
    let fd4 = if model != 0 { read(model + 0x10) } else { 0 };
    let modifier = if fd4 != 0 { read(fd4 + 0x650) } else { 0 };
    let link = if modifier != 0 { read(modifier + 0x50) } else { 0 };
    let bone_ent = read(link);
    let table = if modifier != 0 { read(modifier + 0x68) } else { 0 };
    let mut rec = 0usize;
    if table != 0 && bone_ent != 0 {
        let n = unsafe { std::ptr::read_unaligned((table + 4) as *const i32) };
        let records = read(table + 8);
        let index = read(table + 0x10);
        if (1..64).contains(&n) && records != 0 && index != 0 {
            for i in 0..n as usize {
                let id = unsafe { std::ptr::read_unaligned((index + i * 8) as *const u32) };
                if id == CLAW_TIP_DUMMY {
                    let start = unsafe { std::ptr::read_unaligned((index + i * 8 + 4) as *const i32) };
                    let candidate = records + start.max(0) as usize * 0x50;
                    if unsafe { std::ptr::read_unaligned((candidate + 4) as *const i32) } == CLAW_TIP_BONE {
                        rec = candidate;
                    }
                    break;
                }
            }
        }
    }
    CLAW_TIP_BONE_ENT.store(bone_ent, Ordering::Relaxed);
    CLAW_TIP_REC.store(rec, Ordering::Relaxed);
}

fn set_claw_tip(tip: Option<[f32; 3]>) {
    match tip {
        Some(p) => {
            for i in 0..3 {
                CLAW_TIP_POS[i].store(p[i].to_bits(), Ordering::Relaxed);
            }
            CLAW_TIP_ACTIVE.store(true, Ordering::Relaxed);
        }
        None => CLAW_TIP_ACTIVE.store(false, Ordering::Relaxed),
    }
}

/// Animated dummy-100 position (start of the tip flight), once the wrappers have seen one.
fn claw_tip_anim_position() -> Option<[f32; 3]> {
    CLAW_TIP_ANIM_SEEN
        .load(Ordering::Relaxed)
        .then(|| [0, 1, 2].map(|i| f32::from_bits(CLAW_TIP_ANIM[i].load(Ordering::Relaxed))))
}
