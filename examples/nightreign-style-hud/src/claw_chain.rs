// Claw chain dynamic stretch for the Nightreign-native hookshot (Transplantation feat-nr-nightfarers-to-er, B40).
//
// NR's wire control modifier (0xc8b270) rotates the animated chain about Born00 so that it points at the claw tip
// and stretches it along that axis by |tip - Born00| / |animated end - Born00|. ER pulls every model's world bone
// matrices into CSFD4LocationMtx43ArrayEntity [ent+0x70] (Mtx43, FLVER order) through vf slot 3 (0xb43e30); the dummy
// modifier and the render exporter read that array afterwards (static RE: Saved/.../20261118-claw-chain-re). Only the
// local player's claw model entity (ins 15, 331 bones) gets a copied vftable whose slot 3 calls the original and then
// rewrites FLVER bones 1..75: the links 2..74 carry the stretch, Born00 and the claw head stay rigid, and dummy 100
// (claw tip, bone 75 x local) lands on the simulated tip. After the hookshot window the tip flies back to the
// animated dummy 100 at 90 m/s (NR +0xCC retract) and the entity is left to the animation again.

const CHAIN_ENT_VFT_RVA: usize = 0x2b70c78;
const CHAIN_ENT_PULL_RVA: usize = 0xb43e30;
const CHAIN_MS2WS_VFT_RVA: usize = 0x2b729c0;
/// The runtime bone array of the claw holds FLVER bones 0..78 (79 entries, B43 log), not all 331 FLVER nodes:
/// it ends after the last skinned/dummy-parent bone. The chain needs 1..75; the claw is identified by its dummy
/// 100 record on bone 75 (claw_tip.rs).
const CHAIN_MIN_BONES: u32 = (CHAIN_END_BONE as u32) + 1;
const CHAIN_ROOT_BONE: usize = 1;
const CHAIN_END_BONE: usize = 75;
/// Claw head length past BoneEnd (FLVER dummy 100), used until the runtime offset has been observed.
const CHAIN_TIP_FALLBACK: f32 = 0.265;
const CHAIN_RETRACT_SPEED: f32 = 90.0;
/// Window gap (grab -> pull) during which the chain keeps the hookshot record's tip.
const CLAW_CHAIN_GAP_SECS: f32 = 0.12;
const CHAIN_MIN_ANIM_LEN: f32 = 0.2;
const CHAIN_RATIO_RANGE: (f32, f32) = (0.05, 20.0);
/// vftable qwords copied from [-1] (RTTI locator) on; ER lists slots 0..10, the rest is a margin.
const CHAIN_VFT_COPY_LEN: usize = 24;

type ChainV3 = [f32; 3];
type ChainM3 = [[f32; 3]; 3];

const CHAIN_ZERO: AtomicUsize = AtomicUsize::new(0);
static CHAIN_VFT_COPY: [AtomicUsize; CHAIN_VFT_COPY_LEN] = [CHAIN_ZERO; CHAIN_VFT_COPY_LEN];
static CHAIN_VFT_READY: AtomicBool = AtomicBool::new(false);
static CHAIN_PULL_ORIG: AtomicUsize = AtomicUsize::new(0);
static CHAIN_ENT: AtomicUsize = AtomicUsize::new(0);
static CHAIN_ACTIVE: AtomicBool = AtomicBool::new(false);
static CHAIN_TIP: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
/// Animated (un-stretched) world position of dummy 100, written by the wrapper every pull.
static CHAIN_ANIM_DUMMY: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
static CHAIN_ANIM_SEEN: AtomicBool = AtomicBool::new(false);
/// Dummy 100 position in bone 75's frame, observed from the dummy queries (two matching samples).
static CHAIN_DUMMY_LOCAL: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
static CHAIN_DUMMY_LOCAL_CAND: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
static CHAIN_DUMMY_LOCAL_OK: AtomicBool = AtomicBool::new(false);
static CHAIN_LOGGED: AtomicBool = AtomicBool::new(false);
static CHAIN_HOOK_LOGGED: AtomicUsize = AtomicUsize::new(0);
static CHAIN_SKIP_LOGGED: AtomicBool = AtomicBool::new(false);
static CHAIN_DIAG_LOGGED: AtomicUsize = AtomicUsize::new(0);
static CHAIN_MAIN: Mutex<Option<ChainV3>> = Mutex::new(None);

fn chain_sub(a: ChainV3, b: ChainV3) -> ChainV3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn chain_add(a: ChainV3, b: ChainV3) -> ChainV3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn chain_scale(a: ChainV3, k: f32) -> ChainV3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn chain_dot(a: ChainV3, b: ChainV3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn chain_cross(a: ChainV3, b: ChainV3) -> ChainV3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn chain_len(a: ChainV3) -> f32 {
    chain_dot(a, a).sqrt()
}
fn chain_normalize(a: ChainV3) -> Option<ChainV3> {
    let l = chain_len(a);
    (l.is_finite() && l > 1e-5).then(|| chain_scale(a, 1.0 / l))
}
fn chain_mv(m: &ChainM3, v: ChainV3) -> ChainV3 {
    [chain_dot(m[0], v), chain_dot(m[1], v), chain_dot(m[2], v)]
}
fn chain_mtv(m: &ChainM3, v: ChainV3) -> ChainV3 {
    [
        m[0][0] * v[0] + m[1][0] * v[1] + m[2][0] * v[2],
        m[0][1] * v[0] + m[1][1] * v[1] + m[2][1] * v[2],
        m[0][2] * v[0] + m[1][2] * v[1] + m[2][2] * v[2],
    ]
}
fn chain_mm(a: &ChainM3, b: &ChainM3) -> ChainM3 {
    let mut o = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            o[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    o
}

/// Shortest-arc rotation taking unit `u` onto unit `v` (Rodrigues).
fn chain_rot_between(u: ChainV3, v: ChainV3) -> ChainM3 {
    let c = chain_dot(u, v);
    if c < -0.9999 {
        let axis = chain_normalize(chain_cross(u, [1.0, 0.0, 0.0]))
            .or_else(|| chain_normalize(chain_cross(u, [0.0, 1.0, 0.0])))
            .unwrap_or([0.0, 0.0, 1.0]);
        let mut m = [[0.0; 3]; 3];
        for r in 0..3 {
            for k in 0..3 {
                m[r][k] = 2.0 * axis[r] * axis[k] - if r == k { 1.0 } else { 0.0 };
            }
        }
        return m;
    }
    let w = chain_cross(u, v);
    let s: ChainM3 = [[0.0, -w[2], w[1]], [w[2], 0.0, -w[0]], [-w[1], w[0], 0.0]];
    let s2 = chain_mm(&s, &s);
    let f = 1.0 / (1.0 + c);
    let mut m = [[0.0; 3]; 3];
    for r in 0..3 {
        for k in 0..3 {
            m[r][k] = if r == k { 1.0 } else { 0.0 } + s[r][k] + s2[r][k] * f;
        }
    }
    m
}

/// Mtx43 = 3 rows of float4: rotation in [r][0..3], translation in [r][3].
unsafe fn chain_read_bone(array: usize, i: usize) -> (ChainM3, ChainV3) {
    let p = (array + i * 0x30) as *const f32;
    let f = |k: usize| unsafe { std::ptr::read_unaligned(p.add(k)) };
    (
        [[f(0), f(1), f(2)], [f(4), f(5), f(6)], [f(8), f(9), f(10)]],
        [f(3), f(7), f(11)],
    )
}

unsafe fn chain_write_bone(array: usize, i: usize, r: &ChainM3, t: ChainV3) {
    let p = (array + i * 0x30) as *mut f32;
    for row in 0..3 {
        for c in 0..3 {
            unsafe { std::ptr::write_unaligned(p.add(row * 4 + c), r[row][c]) };
        }
        unsafe { std::ptr::write_unaligned(p.add(row * 4 + 3), t[row]) };
    }
}

fn chain_load3(a: &[AtomicU32; 3]) -> ChainV3 {
    [0, 1, 2].map(|i| f32::from_bits(a[i].load(Ordering::Relaxed)))
}
fn chain_store3(a: &[AtomicU32; 3], v: ChainV3) {
    for i in 0..3 {
        a[i].store(v[i].to_bits(), Ordering::Relaxed);
    }
}

/// Called by the dummy-space wrapper with the original (pre-override) world position of dummy 100.
fn claw_chain_observe_dummy(bone_ent: usize, world: ChainV3) {
    if CHAIN_DUMMY_LOCAL_OK.load(Ordering::Relaxed) || bone_ent == 0 || bone_ent != CHAIN_ENT.load(Ordering::Relaxed) {
        return;
    }
    let array = unsafe { std::ptr::read_unaligned((bone_ent + 0x70) as *const usize) };
    if array == 0 {
        return;
    }
    let (r, t) = unsafe { chain_read_bone(array, CHAIN_END_BONE) };
    let local = chain_mtv(&r, chain_sub(world, t));
    let len = chain_len(local);
    if !(0.05..1.0).contains(&len) {
        return;
    }
    let cand = chain_load3(&CHAIN_DUMMY_LOCAL_CAND);
    if chain_len(chain_sub(cand, local)) < 0.01 {
        chain_store3(&CHAIN_DUMMY_LOCAL, local);
        CHAIN_DUMMY_LOCAL_OK.store(true, Ordering::Relaxed);
        log_line(format!(
            "[nightfarer] claw chain dummy 100 local ({:.3},{:.3},{:.3}) |{len:.3}| m",
            local[0], local[1], local[2]
        ));
    } else {
        chain_store3(&CHAIN_DUMMY_LOCAL_CAND, local);
    }
}

unsafe fn claw_chain_rewrite(ent: usize) {
    if unsafe { std::ptr::read_unaligned((ent + 0x68) as *const u32) } < CHAIN_MIN_BONES {
        return;
    }
    let array = unsafe { std::ptr::read_unaligned((ent + 0x70) as *const usize) };
    if array == 0 {
        return;
    }
    let (_, p0) = unsafe { chain_read_bone(array, CHAIN_ROOT_BONE) };
    let (r_end, e) = unsafe { chain_read_bone(array, CHAIN_END_BONE) };
    let (_, t_prev) = unsafe { chain_read_bone(array, CHAIN_END_BONE - 1) };
    // dummy 100 offset from BoneEnd in world space
    let o = if CHAIN_DUMMY_LOCAL_OK.load(Ordering::Relaxed) {
        chain_mv(&r_end, chain_load3(&CHAIN_DUMMY_LOCAL))
    } else {
        let axis = chain_normalize(chain_sub(e, t_prev)).or_else(|| chain_normalize(chain_sub(e, p0))).unwrap_or([0.0; 3]);
        chain_scale(axis, CHAIN_TIP_FALLBACK)
    };
    let anim_dummy = chain_add(e, o);
    if anim_dummy.iter().all(|x| x.is_finite()) {
        chain_store3(&CHAIN_ANIM_DUMMY, anim_dummy);
        CHAIN_ANIM_SEEN.store(true, Ordering::Relaxed);
    }
    if !CHAIN_ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    let tip = chain_load3(&CHAIN_TIP);
    let anim_len = chain_len(chain_sub(e, p0));
    if !anim_len.is_finite() || anim_len < CHAIN_MIN_ANIM_LEN || !tip.iter().all(|x| x.is_finite()) {
        return;
    }
    let u = chain_scale(chain_sub(e, p0), 1.0 / anim_len);
    let Some(mut b) = chain_normalize(chain_sub(tip, p0)) else { return };
    let mut rq = chain_rot_between(u, b);
    // aim so that BoneEnd + rotated head offset lands on the tip
    for _ in 0..3 {
        let q = chain_sub(tip, chain_mv(&rq, o));
        let Some(nb) = chain_normalize(chain_sub(q, p0)) else { return };
        b = nb;
        rq = chain_rot_between(u, b);
    }
    let q = chain_sub(tip, chain_mv(&rq, o));
    let ratio = (chain_dot(chain_sub(q, p0), b) / anim_len).clamp(CHAIN_RATIO_RANGE.0, CHAIN_RATIO_RANGE.1);
    let k = ratio - 1.0;
    for i in CHAIN_ROOT_BONE..=CHAIN_END_BONE {
        let (r, t) = unsafe { chain_read_bone(array, i) };
        let d = chain_mv(&rq, chain_sub(t, p0));
        let t2 = chain_add(chain_add(p0, d), chain_scale(b, k * chain_dot(d, b)));
        let mut r2 = chain_mm(&rq, &r);
        if i > CHAIN_ROOT_BONE && i < CHAIN_END_BONE {
            // (I + k b b^T) R: the links stretch along the chain axis, root and claw head stay rigid
            for c in 0..3 {
                let along = k * (b[0] * r2[0][c] + b[1] * r2[1][c] + b[2] * r2[2][c]);
                for row in 0..3 {
                    r2[row][c] += b[row] * along;
                }
            }
        }
        if t2.iter().all(|x| x.is_finite()) && r2.iter().flatten().all(|x| x.is_finite()) {
            unsafe { chain_write_bone(array, i, &r2, t2) };
        }
    }
    if !CHAIN_LOGGED.swap(true, Ordering::Relaxed) {
        // dummy 100 after the rewrite = new BoneEnd x (offset in the old BoneEnd frame)
        let (r_e2, e2) = unsafe { chain_read_bone(array, CHAIN_END_BONE) };
        let d2 = chain_add(e2, chain_mv(&r_e2, chain_mtv(&r_end, o)));
        log_line(format!(
            "[nightfarer] claw chain stretch: root ({:.2},{:.2},{:.2}) anim end ({:.2},{:.2},{:.2}) len {anim_len:.2} -> tip ({:.2},{:.2},{:.2}) ratio {ratio:.2}, dummy 100 now ({:.2},{:.2},{:.2}), local offset {}, thread {:?}",
            p0[0], p0[1], p0[2], e[0], e[1], e[2], tip[0], tip[1], tip[2], d2[0], d2[1], d2[2],
            if CHAIN_DUMMY_LOCAL_OK.load(Ordering::Relaxed) { "observed" } else { "fallback" },
            std::thread::current().id()
        ));
    }
}

/// Copied-vftable slot 3 of the claw model's bone entity.
unsafe extern "win64" fn claw_chain_pull(this: usize, a2: usize, a3: usize, a4: usize) -> usize {
    let orig: unsafe extern "win64" fn(usize, usize, usize, usize) -> usize =
        unsafe { std::mem::transmute(CHAIN_PULL_ORIG.load(Ordering::Relaxed)) };
    let ret = unsafe { orig(this, a2, a3, a4) };
    if this != 0 && this == CHAIN_ENT.load(Ordering::Relaxed) {
        unsafe { claw_chain_rewrite(this) };
    }
    ret
}

/// Per frame (main thread): find the local player's claw bone entity and give it the copied vftable.
fn install_claw_chain(player: &PlayerIns) {
    let read = |a: usize| -> usize { if a == 0 { 0 } else { unsafe { std::ptr::read_unaligned(a as *const usize) } } };
    let image = Program::current().image().as_ptr() as usize;
    let base = player as *const PlayerIns as usize;
    let ins_mgr = read(base + PLAYER_MODEL_INS_OFFSET);
    let model = if ins_mgr != 0 { read(ins_mgr + 0x28 + 15 * 8) } else { 0 };
    let fd4 = if model != 0 { read(model + 0x10) } else { 0 };
    let ent_fd4 = if fd4 != 0 { read(fd4 + 0x640) } else { 0 };
    // the dummy modifier's bone entity (claw_tip.rs, proven by the tip override) is the authoritative one
    let ent_tip = CLAW_TIP_BONE_ENT.load(Ordering::Relaxed);
    let ent = if ent_tip != 0 { ent_tip } else { ent_fd4 };
    let copy = CHAIN_VFT_COPY.as_ptr() as usize + 8;
    let vft = read(ent);
    if ent == 0 || (vft != copy && vft != image + CHAIN_ENT_VFT_RVA) {
        if ent != 0 && CHAIN_DIAG_LOGGED.swap(ent, Ordering::Relaxed) != ent {
            let count = |e: usize| if e != 0 { unsafe { std::ptr::read_unaligned((e + 0x68) as *const u32) } } else { 0 };
            log_line(format!(
                "[nightfarer] claw chain not hooked: tip-modifier ent {ent_tip:x} (vft rva {:x}, {} bones), fd4+0x640 ent {ent_fd4:x} (vft rva {:x}, {} bones)",
                read(ent_tip).wrapping_sub(image), count(ent_tip), read(ent_fd4).wrapping_sub(image), count(ent_fd4)
            ));
        }
        CHAIN_ENT.store(0, Ordering::Relaxed);
        return;
    }
    let bones = unsafe { std::ptr::read_unaligned((ent + 0x68) as *const u32) };
    if bones < CHAIN_MIN_BONES || bones > 1024 || CLAW_TIP_REC.load(Ordering::Relaxed) == 0 {
        if CHAIN_DIAG_LOGGED.swap(ent, Ordering::Relaxed) != ent {
            log_line(format!("[nightfarer] claw chain not hooked: ent {ent:x} has {} bones", unsafe { std::ptr::read_unaligned((ent + 0x68) as *const u32) }));
        }
        CHAIN_ENT.store(0, Ordering::Relaxed);
        return;
    }
    if vft == copy {
        CHAIN_ENT.store(ent, Ordering::Relaxed);
        return;
    }
    let src = read(read(ent + 0x50));
    if src == 0 || read(src) != image + CHAIN_MS2WS_VFT_RVA {
        if !CHAIN_SKIP_LOGGED.swap(true, Ordering::Relaxed) {
            log_line(format!(
                "[nightfarer] claw chain skipped: ent {ent:x} source {src:x} vft rva {:x}",
                read(src).wrapping_sub(image)
            ));
        }
        CHAIN_ENT.store(0, Ordering::Relaxed);
        return;
    }
    if !CHAIN_VFT_READY.load(Ordering::Relaxed) {
        let orig_vft = image + CHAIN_ENT_VFT_RVA;
        let pull = read(orig_vft + 3 * 8);
        if pull != image + CHAIN_ENT_PULL_RVA {
            if !CHAIN_SKIP_LOGGED.swap(true, Ordering::Relaxed) {
                log_line(format!("[nightfarer] claw chain skipped: vft slot 3 rva {:x}", pull.wrapping_sub(image)));
            }
            return;
        }
        for (i, slot) in CHAIN_VFT_COPY.iter().enumerate() {
            slot.store(read(orig_vft - 8 + i * 8), Ordering::Relaxed);
        }
        CHAIN_PULL_ORIG.store(pull, Ordering::Relaxed);
        CHAIN_VFT_COPY[1 + 3].store(claw_chain_pull as *const () as usize, Ordering::Relaxed);
        CHAIN_VFT_READY.store(true, Ordering::Release);
    }
    CHAIN_ENT.store(ent, Ordering::Relaxed);
    unsafe { std::ptr::write_volatile(ent as *mut usize, copy) };
    if CHAIN_HOOK_LOGGED.swap(ent, Ordering::Relaxed) != ent {
        log_line(format!("[nightfarer] claw chain entity hooked: ent {ent:x}, {} bones, source MS2WS {src:x}", unsafe { std::ptr::read_unaligned((ent + 0x68) as *const u32) }));
    }
}

/// Per frame (main thread) after the hookshot update: `tip` is the simulated claw tip while the hookshot window is
/// open; afterwards the tip flies back to the animated dummy 100 and the chain is released.
fn update_claw_chain(dt: f32, tip: Option<ChainV3>) {
    let Ok(mut st) = CHAIN_MAIN.lock() else { return };
    if CHAIN_ENT.load(Ordering::Relaxed) == 0 {
        *st = None;
    } else if let Some(t) = tip {
        if st.is_none() {
            CHAIN_LOGGED.store(false, Ordering::Relaxed);
        }
        *st = Some(t);
    } else if let Some(cur) = *st {
        let home = CHAIN_ANIM_SEEN.load(Ordering::Relaxed).then(|| chain_load3(&CHAIN_ANIM_DUMMY));
        *st = home.and_then(|home| {
            let d = chain_sub(home, cur);
            let dist = chain_len(d);
            let step = CHAIN_RETRACT_SPEED * dt;
            (dist.is_finite() && dist > step.max(0.05)).then(|| chain_add(cur, chain_scale(d, step / dist)))
        });
        if st.is_none() {
            log_line("[nightfarer] claw chain retracted");
        }
    }
    match *st {
        Some(t) => {
            chain_store3(&CHAIN_TIP, t);
            CHAIN_ACTIVE.store(true, Ordering::Release);
        }
        None => CHAIN_ACTIVE.store(false, Ordering::Release),
    }
}

#[cfg(test)]
mod claw_chain_tests {
    use super::*;

    #[test]
    fn rot_between_maps_u_onto_v() {
        let u = chain_normalize([0.0, -1.0, 0.2]).unwrap();
        let v = chain_normalize([0.7, 0.1, -0.7]).unwrap();
        let r = chain_rot_between(u, v);
        let w = chain_mv(&r, u);
        assert!(chain_len(chain_sub(w, v)) < 1e-5);
        let anti = chain_rot_between(u, chain_scale(u, -1.0));
        assert!(chain_len(chain_add(chain_mv(&anti, u), u)) < 1e-5);
    }
}
