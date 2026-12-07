// Nightfarer hero weapon models (Transplantation feat-nr-nightfarers-to-er, SPEC-NR-103).
//
// NR shows each hero's skill/ultimate weapon model on the hero (Wylder: the claw and the pile bunker on
// the left forearm, WepAbsorpPos default dummies 450/451, GA c0000 440/441) and resolves TAE dummy categories 5/6 on them
// (e.g. claw tip 5100, claw root 5120). ER 2.7.2.0 has no such model slots. While a nightfarer role is
// active this module borrows the local player's arrow-case / bolt-pouch models (ChrAsmModelRes 8/9 ->
// CSChrAsmModelIns 15/16; static RE: Saved/mod-probe/feat-nr-nightfarers-to-er/20261117-hero-weapon-model-re):
//   A1 loader  : res 8/9 load the hero skill/ultimate weapon rows (their equipModelId -> parts WP_A_59xx);
//   A2 attach  : ins 15/16 attach to the hero dummies instead of PlayerCommonParam's quiver dummies;
//   A3 dummies : the category resolver's jump-table entries 5/6 return ins 15/16 (vanilla: 27, invalid);
//   A4 anims   : ins 15/16 follow the character animation like NR hero weapons (quiver branch clears it).
// Arrow case and bolt pouch are not shown while a role is active. Hooks only compare pointers published
// each frame by update_nightfarer_slots; nothing is dereferenced inside them.

const HERO_LOAD_HOOK_RVA: usize = 0x9e973e;
const HERO_LOAD_HOOK_BYTES: [u8; 8] = [0x33, 0xdb, 0x38, 0x9d, 0x90, 0x02, 0x00, 0x00];
const HERO_ATTACH_15_RVA: usize = 0x9ef56b;
const HERO_ATTACH_16_RVA: usize = 0x9ef656;
const HERO_ATTACH_BYTES: [u8; 6] = [0x8b, 0x08, 0x89, 0x4c, 0x24, 0x64];
/// ER 2.7.2.0: ins 15/16 branch right after `mov [rsp+0x6C], r12b` (r12 = 0), which clears the instance's
/// "follow the character animation" flag; NR's hero-weapon branch writes 1 there (static RE:
/// Saved/.../20261118-weapon-anim-re). Setting it makes the model play the weapon animation whose ID matches
/// the character's current animation (falls back to a999_000000).
const HERO_ANIM_FOLLOW_15_RVA: usize = 0x9ef583;
const HERO_ANIM_FOLLOW_16_RVA: usize = 0x9ef66e;
const HERO_ANIM_FOLLOW_BYTES: [u8; 6] = [0x33, 0xd2, 0x48, 0x8d, 0x4d, 0x88];
const DMY_CATEGORY_FN_RVA: usize = 0xb67570;
const DMY_CATEGORY_FN_BYTES: [u8; 12] = [0x44, 0x8b, 0x09, 0x44, 0x8b, 0xd2, 0x41, 0xb8, 0x1b, 0x00, 0x00, 0x00];
const DMY_CATEGORY_TABLE_RVA: usize = 0xb67650;
/// Expected table entries 0..=6 (RVAs): body, ins 2, 3, 4, 5, then 5/6 -> invalid (27).
const DMY_CATEGORY_TABLE_EXPECTED: [u32; 7] = [0xb675cf, 0xb675d7, 0xb675e1, 0xb675eb, 0xb675f5, 0xb6764b, 0xb6764b];
const PLAYER_MODEL_RES_OFFSET: usize = 0x640;
const PLAYER_MODEL_INS_OFFSET: usize = 0x648;

/// (role marker, skill model dummy, ultimate model dummy): the default attach points (NR WepAbsorpPos
/// .abilityDummyPolyId, -1 = shown only inside TAE 719 windows). NR 450/451 (left forearm) are added to GA c0000
/// as 440/441, because GA already uses 450-453 for effect points.
/// HERO_NO_MODEL: that hero has no model in the slot (res and instance stay vanilla).
const HERO_NO_MODEL: i32 = i32::MIN;
const HERO_MODEL_DUMMY_TABLE: &[(i32, i32, i32)] = &[
    (880000, 440, 441),                // Wylder: claw / pile bunker on the left forearm, always shown
    (880100, -1, -1),                  // Guardian: halberd wp_a_5910 (weapon-hide window, below), wings wp_a_6912 (719 slot 3 -> 20)
    (880200, -1, -1),                  // Ironeye: dagger wp_a_5924 (719 slot 2 -> 21), bow wp_a_5922 (slot 3 -> 21)
    (880400, HERO_NO_MODEL, -1),       // Raider: stele wp_a_5941 (719 slot 3 -> 20)
    (880300, -1, -1),                  // Duchess: dagger wp_a_5931 (719 slot 2 -> 21), cloak wp_a_5932 (slot 3 -> 20)
    (880800, HERO_NO_MODEL, -1),       // Scholar: ultimate wp_a_5982 (719 slot 3 -> 454); bone-bound skill weapon not shown
    (880600, 443, HERO_NO_MODEL),      // Recluse: skill wp_a_5961 (orb anchors only, dummies 301-303 = category 5 -> 5301-5303), NR WepAbsorpPos 453 -> GA 443
    (880900, -1, -1),                  // Undertaker: trance veil wp_a_5991 skeleton-bound while the trance rows are on (HERO_MODEL_SKELETON_WINDOW); hammer wp_a_5992 only in its 719 windows (dummy 20)
    (880700, 444, HERO_NO_MODEL),      // Executor: katana wp_a_5971 hangs at the left hip outside its 719 windows and follows the animation inside them, as NR shows it (user screenshots 2026-12-06); B87's model-1 mesh wp_a_5972 (weapon 88971000) rendered as a second bare blade and is not shown. B90: NR WepAbsorpPos 570 hangs it at 2454 = dummy 454 of the Executor armor bd_m_5070 (edge up), added to GA c0000 as 444; ER katana dummy 30 has the opposite forward (edge down)
    (880500, -1, HERO_NO_MODEL),       // Revenant: harp wp_a_5951 (719 slot 2 -> 454 in every Necromance clip); ult/extra models not ported
];

/// (role marker, hero slot): static hero models that keep the vanilla "follow the character animation" flag 0 (A4 skipped).
/// B87: the Executor sheath wp_a_5972 is one static mesh without a weapon skeleton or animations (like ER sheath models
/// WP_A_xxxx_1, which ER shows at the hang dummies); a weapon animation lookup would only find a999_000000.
const HERO_MODEL_STATIC: &[(i32, usize)] = &[];
/// build.md B88: hero models that sit still at their default dummy outside the 719 windows and follow the character
/// animation inside them (Executor katana: on the hip, drawn in the skill).
const HERO_MODEL_STATIC_OUTSIDE_719: &[(i32, usize)] = &[(880700, 0)];
static HERO_MODEL_NO_FOLLOW: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

/// NR TAE 719 ShowHeroWeapon (static RE: Saved/.../20261119-719-display-re): a per-frame attach-point override for
/// the hero weapon slots (SlotID 2 skill -> ins 15, 3 ultimate -> ins 16), reset every frame; -1 removes the model
/// (NR destroys the instance, as the A2 hide path here does). The raw event reaches the 530 dispatch hook (E1).
static HERO_719_FRAME: AtomicU32 = AtomicU32::new(0);
static HERO_719_SEEN: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static HERO_719_HITS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
static HERO_719_LOGGED: [AtomicU64; 2] = [AtomicU64::new(u64::MAX), AtomicU64::new(u64::MAX)];
/// Dummy actually handed to the attach tail this frame (A2 points rax here).
static HERO_MODEL_DUMMY_USED: [AtomicI32; 2] = [AtomicI32::new(-1), AtomicI32::new(-1)];

/// (role marker, hero slot 0 = ins 15 / 1 = ins 16, dummy): shown while TAE 710 HideEquippedWeapon hides the
/// right-hand weapon (CSChrAsmModelIns+0x2D0 bit 2, copied from the time-act every frame; static RE
/// Saved/.../20261119-719-display-re 1.2). Guardian holds his NR starting halberd in the ultimate (user request, B45).
const HERO_MODEL_HIDE_WINDOW: &[(i32, usize, i32)] = &[(880100, 0, 20)];
const CHRASM_HIDE_BITS_OFFSET: usize = 0x2D0;
const HIDE_RIGHT_HAND_BIT: u32 = 2;
static HERO_HIDE_WINDOW_DUMMY: [AtomicI32; 2] = [AtomicI32::new(-1), AtomicI32::new(-1)];

/// (role marker, hero slot 0 = ins 15 / 1 = ins 16, SpEffects): a skeleton-bound hero model shown while the player has
/// any of the SpEffects. NR: the Undertaker's skill weapon 60900000 (wp_a_5091, here 5991) uses WepAbsorpPos 590
/// (isSkeletonBind 1) and stays on the hero; the trance VFX rows fade its material in/out (503900/503950 ->
/// MaterialExParam 6000 0->1 in 0.15 s, 503901 1->0). The port shows it in ins 15 while the trance rows (709000/709010
/// and the 0.25 s end rows 709001/709011) are on, and hides it otherwise (no material fade).
/// ER 2.7.2.0 (static RE Saved/mod-probe/feat-nr-nightfarers-to-er/20261119-undertaker-visuals/re): the per-ins update
/// tail binds a live instance whose attach dummy is -1 to the character skeleton (0x9efb1f `cmp [rsp+0x64],-1` ->
/// 0x9f5100: model [+0x170] = 1, [+0x150] = chr, bone map by name 0xb6dbf0) instead of attaching it to a dummy
/// (0x9f4f80: [+0x170] = 2, [+0x174] = dummy). ER's own skeleton-bound weapons get there the same way (WepAbsorpPos
/// 55/62/410: 0xd58e10 isSkeletonBind -> dummy -1 at 0x9ef18f). So A2 keeps the instance (r13b) and hands -1 to the
/// tail; A4 leaves the follow-animation flag at vanilla 0 (the veil package has a skeleton only, no animations).
const HERO_MODEL_SKELETON_WINDOW: &[(i32, usize, &[i32])] = &[(880900, 0, &[709000, 709010, 709001, 709011])];
static HERO_SKELETON_SHOWN: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
/// build.md B59: the core now clears the trance row and adds the end flash a few updates later (an add into the occupied
/// slot replaced it in place and kept the endless timer); the model stays shown through gaps up to this many frames
/// instead of being unbound and bound again.
const HERO_SKELETON_HIDE_DELAY_FRAMES: u32 = 12;
static HERO_SKELETON_ABSENT: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
static HERO_SKELETON_ATTACH_LOGGED: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
/// Dummy value handed to the attach tail for a skeleton-bound model.
static HERO_SKELETON_DUMMY: AtomicI32 = AtomicI32::new(-1);

/// Skeleton-bind teardown (2026-11-20 crash: eldenring.exe+0xb483f1 in CSFD4LocationChrAsmMdlObjMapperModifier
/// vfunc 8 on a location worker, one frame after the veil was hidden; static RE in build.md B57).
/// 0x9f5100 builds the model's bone map by name ([model+0x160], 0xb6dbf0) and a mapper modifier that keeps a raw pointer
/// to it (modifier+0x88, constructor 0xb47f50). The unbind 0x9f74f0 (model destructor 0x9f3f40, rebinds) only queues the
/// modifier's removal (0x9f3530 -> 0xb735a0 enqueues a command on the location's +0x640 queue) but frees the bone map at
/// once (0xb6dba0 + allocator [0x143D8E3A8] vtable +0x68). A location job that runs before the queue drains reads the
/// freed map; after its memory was reused (count != 0, data null) the worker crashed. The veil is unbound at every
/// trance end, so U1 (0x9f755e `mov rsi,[rdi+0x160]`) takes the veil's map out of the model (the unbind then skips the
/// free) and update_hero_models frees it VEIL_MAP_FREE_DELAY frames later the way 0x9f756a does.
const SKELETON_UNBIND_MAP_RVA: usize = 0x9f755e;
const SKELETON_UNBIND_MAP_BYTES: [u8; 10] = [0x48, 0x8b, 0xb7, 0x60, 0x01, 0x00, 0x00, 0x48, 0x85, 0xf6];
const BONE_MAP_DTOR_RVA: usize = 0xb6dba0;
const BONE_MAP_DTOR_BYTES: [u8; 13] = [0x40, 0x53, 0x48, 0x83, 0xec, 0x30, 0x48, 0xc7, 0x44, 0x24, 0x20, 0xfe, 0xff];
/// `mov rbx,[rip+0x3396e37]` at 0x9f756a: the allocator the unbind frees the bone map with (global 0x3d8e3a8).
const BONE_MAP_ALLOCATOR_LOAD_RVA: usize = 0x9f756a;
const BONE_MAP_ALLOCATOR_LOAD_BYTES: [u8; 7] = [0x48, 0x8b, 0x1d, 0x37, 0x6e, 0x39, 0x03];
const BONE_MAP_ALLOCATOR_GLOBAL_RVA: usize = 0x3d8e3a8;
const VEIL_MAP_FREE_DELAY: u32 = 90;
static GAME_IMAGE: AtomicUsize = AtomicUsize::new(0);
/// Deferred free verified (dtor and allocator bytes match ER 2.7.2.0); otherwise kept maps are leaked (never freed).
static BONE_MAP_FREE_OK: AtomicBool = AtomicBool::new(false);
/// Model instances of the skeleton-bound hero slots (recorded while shown).
static HERO_SKELETON_MODEL: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
/// Bone maps taken out of an unbinding veil: (map, HERO_719_FRAME when taken).
static DEFERRED_BONE_MAPS: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

/// U1 (any thread running the ChrAsm update): rdi = the model being unbound, before `mov rsi,[rdi+0x160]`.
fn skeleton_unbind_map_hook(regs: *mut ilhook::x64::Registers) {
    let regs = unsafe { &mut *regs };
    let model = regs.rdi;
    if model == 0 || !HERO_SKELETON_MODEL.iter().any(|m| m.load(Ordering::Relaxed) == model) {
        return;
    }
    let slot = (model + 0x160) as *mut u64;
    let map = unsafe { std::ptr::read_unaligned(slot) };
    if map == 0 {
        return;
    }
    unsafe { std::ptr::write_unaligned(slot, 0) };
    let frame = HERO_719_FRAME.load(Ordering::Relaxed);
    let pending = match DEFERRED_BONE_MAPS.lock() {
        Ok(mut queue) => {
            queue.push((map, frame));
            queue.len()
        }
        Err(_) => 0,
    };
    log_line(format!("[nightfarer] skeleton unbind: veil bone map kept alive ({pending} pending, freed after {VEIL_MAP_FREE_DELAY} frames)"));
}

/// Main thread, per frame: free the kept bone maps once the mapper modifier removal has long been applied.
fn free_deferred_bone_maps() {
    let frame = HERO_719_FRAME.load(Ordering::Relaxed);
    let due: Vec<u64> = {
        let Ok(mut queue) = DEFERRED_BONE_MAPS.lock() else { return };
        if queue.is_empty() {
            return;
        }
        let (due, keep): (Vec<_>, Vec<_>) = queue.drain(..).partition(|(_, taken)| frame.wrapping_sub(*taken) >= VEIL_MAP_FREE_DELAY);
        *queue = keep;
        due.into_iter().map(|(map, _)| map).collect()
    };
    let image = GAME_IMAGE.load(Ordering::Relaxed);
    if due.is_empty() || image == 0 || !BONE_MAP_FREE_OK.load(Ordering::Relaxed) {
        return; // unverified build: leak (a bone map is a few hundred bytes)
    }
    for map in due {
        unsafe {
            let dtor: extern "system" fn(u64) = std::mem::transmute(image + BONE_MAP_DTOR_RVA);
            dtor(map);
            let allocator = std::ptr::read_unaligned((image + BONE_MAP_ALLOCATOR_GLOBAL_RVA) as *const u64);
            if allocator == 0 {
                continue;
            }
            let vtable = std::ptr::read_unaligned(allocator as *const u64);
            let free: extern "system" fn(u64, u64) = std::mem::transmute(std::ptr::read_unaligned((vtable + 0x68) as *const u64));
            free(allocator, map);
        }
        log_line("[nightfarer] skeleton unbind: kept veil bone map freed");
    }
}

fn verify_bone_map_free(image: usize) -> bool {
    let bytes = |rva: usize, n: usize| unsafe { std::slice::from_raw_parts((image + rva) as *const u8, n) };
    bytes(BONE_MAP_DTOR_RVA, BONE_MAP_DTOR_BYTES.len()) == BONE_MAP_DTOR_BYTES
        && bytes(BONE_MAP_ALLOCATOR_LOAD_RVA, BONE_MAP_ALLOCATOR_LOAD_BYTES.len()) == BONE_MAP_ALLOCATOR_LOAD_BYTES
}

/// The skeleton-window rule of `marker`'s hero slot, if any.
fn hero_skeleton_rule(marker: i32, slot: usize) -> Option<&'static [i32]> {
    HERO_MODEL_SKELETON_WINDOW.iter().find(|(m, s, _)| *m == marker && *s == slot).map(|(_, _, sps)| *sps)
}

/// NR c0000 dummy -> GA c0000 dummy for hero weapon attach points (450-453 are GA effect points).
fn hero_719_dummy(nr: i32) -> i32 {
    match nr {
        450 => 440,
        451 => 441,
        452 => 442,
        453 => 443,
        2454 => 444, // NR category 2 (body armor bd_m_5070) dummy 454: Executor katana hang point, GA c0000 444
        d => d,
    }
}

/// E1 (TAE dispatch, any thread): raw event 719 of the local player, every frame of its window.
fn note_hero_719(payload: usize) {
    let slot_id: i32 = unsafe { std::ptr::read_unaligned(payload as *const i32) };
    let slot = match slot_id {
        2 => 0,
        3 => 1,
        _ => return, // 4 (extra -> ins 17) waits for the A1' loader
    };
    let mdl0: i32 = unsafe { std::ptr::read_unaligned((payload + 4) as *const i32) };
    let frame = HERO_719_FRAME.load(Ordering::Relaxed) as u64;
    HERO_719_SEEN[slot].store(frame << 32 | mdl0 as u32 as u64, Ordering::Relaxed);
    HERO_719_HITS[slot].fetch_add(1, Ordering::Relaxed);
}

/// Attach dummy of hero slot `slot` this frame: the 719 override inside a window, else the default.
fn hero_model_dummy_now(slot: usize) -> i32 {
    let seen = HERO_719_SEEN[slot].load(Ordering::Relaxed);
    let frame = HERO_719_FRAME.load(Ordering::Relaxed) as u64;
    if seen != 0 && frame.wrapping_sub(seen >> 32) <= 1 {
        let nr = seen as u32 as i32;
        if nr < 0 { -1 } else { hero_719_dummy(nr) }
    } else {
        let hide_dummy = HERO_HIDE_WINDOW_DUMMY[slot].load(Ordering::Relaxed);
        let mgr = PLAYER_MODEL_INS.load(Ordering::Relaxed) as usize;
        if hide_dummy >= 0 && mgr != 0 {
            let bits = unsafe { std::ptr::read_unaligned((mgr + CHRASM_HIDE_BITS_OFFSET) as *const u32) };
            if bits & HIDE_RIGHT_HAND_BIT != 0 {
                return hide_dummy;
            }
        }
        HERO_MODEL_DUMMIES[slot].load(Ordering::Relaxed)
    }
}

/// Main thread, per frame: advance the 719 frame tag and log window edges (hits per window).
static HERO_HIDE_WINDOW_LOGGED: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

fn update_hero_719() {
    let frame = HERO_719_FRAME.fetch_add(1, Ordering::Relaxed).wrapping_add(1) as u64;
    let mgr = PLAYER_MODEL_INS.load(Ordering::Relaxed) as usize;
    for slot in 0..2 {
        let rule = HERO_HIDE_WINDOW_DUMMY[slot].load(Ordering::Relaxed);
        let shown = rule >= 0
            && mgr != 0
            && unsafe { std::ptr::read_unaligned((mgr + CHRASM_HIDE_BITS_OFFSET) as *const u32) } & HIDE_RIGHT_HAND_BIT != 0;
        if HERO_HIDE_WINDOW_LOGGED[slot].swap(shown, Ordering::Relaxed) != shown {
            log_line(format!("[nightfarer] weapon-hide window slot {}: {} (dummy {rule})", slot + 2, if shown { "show" } else { "end" }));
        }
    }
    for slot in 0..2 {
        let seen = HERO_719_SEEN[slot].load(Ordering::Relaxed);
        let active = seen != 0 && frame.wrapping_sub(seen >> 32) <= 1;
        let key = if active { seen as u32 as u64 } else { u64::MAX };
        let prev = HERO_719_LOGGED[slot].swap(key, Ordering::Relaxed);
        if prev != key {
            let hits = HERO_719_HITS[slot].swap(0, Ordering::Relaxed);
            if active {
                log_line(format!("[nightfarer] 719 slot {} window: dummy {} -> {}", slot + 2, seen as u32 as i32, hero_model_dummy_now(slot)));
            } else {
                log_line(format!("[nightfarer] 719 slot {} window ended after {hits} dispatches", slot + 2));
            }
        }
    }
}

/// Hero weapon param ids loaded into res 8/9 (0 = no override) and the dummies ins 15/16 attach to.
static HERO_MODEL_WEAPONS: [AtomicI32; 2] = [AtomicI32::new(0), AtomicI32::new(0)];
static HERO_MODEL_DUMMIES: [AtomicI32; 2] = [AtomicI32::new(-1), AtomicI32::new(-1)];
/// The local player's ChrAsmModelRes / CSChrAsmModelIns, published per frame.
static PLAYER_MODEL_RES: AtomicU64 = AtomicU64::new(0);
static PLAYER_MODEL_INS: AtomicU64 = AtomicU64::new(0);
static HERO_MODEL_LOAD_LOGGED: [AtomicI32; 2] = [AtomicI32::new(0), AtomicI32::new(0)];
static HERO_MODEL_ATTACH_LOGGED: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

/// Per frame (update_nightfarer_slots): publish the player's model managers and the active hero models.
fn update_hero_models(player: &PlayerIns, active: Option<(i32, i32, i32)>) {
    update_hero_719();
    let base = player as *const PlayerIns as usize;
    PLAYER_MODEL_RES.store(unsafe { std::ptr::read_unaligned((base + PLAYER_MODEL_RES_OFFSET) as *const u64) }, Ordering::Relaxed);
    PLAYER_MODEL_INS.store(unsafe { std::ptr::read_unaligned((base + PLAYER_MODEL_INS_OFFSET) as *const u64) }, Ordering::Relaxed);
    let (skill, ultimate, dummies) = match active {
        // Only heroes with an entry show models (Guardian's weapons have no model yet: wings wait for 719, B39).
        Some((marker, skill, ultimate)) => match HERO_MODEL_DUMMY_TABLE.iter().find(|(m, _, _)| *m == marker) {
            Some((_, s, u)) => (
                if *s == HERO_NO_MODEL { 0 } else { skill },
                if *u == HERO_NO_MODEL { 0 } else { ultimate },
                ((*s).max(-1), (*u).max(-1)),
            ),
            None => (0, 0, (-1, -1)),
        },
        None => (0, 0, (-1, -1)),
    };
    if skill > 0 && crate::revenant_cleanup::log_enabled() {
        log_hero_model_state(PLAYER_MODEL_RES.load(Ordering::Relaxed), PLAYER_MODEL_INS.load(Ordering::Relaxed));
    }
    HERO_MODEL_WEAPONS[0].store(skill, Ordering::Relaxed);
    HERO_MODEL_WEAPONS[1].store(ultimate, Ordering::Relaxed);
    HERO_MODEL_DUMMIES[0].store(dummies.0, Ordering::Relaxed);
    HERO_MODEL_DUMMIES[1].store(dummies.1, Ordering::Relaxed);
    for slot in 0..2 {
        let in_719 = {
            let seen = HERO_719_SEEN[slot].load(Ordering::Relaxed);
            seen != 0 && (HERO_719_FRAME.load(Ordering::Relaxed) as u64).wrapping_sub(seen >> 32) <= 1
        };
        let still = active.is_some_and(|(marker, _, _)| {
            HERO_MODEL_STATIC.contains(&(marker, slot)) || (!in_719 && HERO_MODEL_STATIC_OUTSIDE_719.contains(&(marker, slot)))
        });
        HERO_MODEL_NO_FOLLOW[slot].store(still, Ordering::Relaxed);
    }
    for slot in 0..2 {
        let rule = active
            .and_then(|(marker, _, _)| HERO_MODEL_HIDE_WINDOW.iter().find(|(m, s, _)| *m == marker && *s == slot))
            .map(|(_, _, d)| *d)
            .unwrap_or(-1);
        HERO_HIDE_WINDOW_DUMMY[slot].store(rule, Ordering::Relaxed);
    }
    // skeleton-bound models (HERO_MODEL_SKELETON_WINDOW): shown while the player has one of the rule's SpEffects
    for slot in 0..2 {
        let rule = active
            .filter(|_| HERO_MODEL_WEAPONS[slot].load(Ordering::Relaxed) > 0)
            .and_then(|(marker, _, _)| hero_skeleton_rule(marker, slot));
        let rows_on = rule.is_some_and(|sps| sps.iter().any(|&sp| chr_has_speffect(&player.chr_ins, sp)));
        let shown = if rows_on {
            HERO_SKELETON_ABSENT[slot].store(0, Ordering::Relaxed);
            true
        } else {
            let absent = HERO_SKELETON_ABSENT[slot].fetch_add(1, Ordering::Relaxed) + 1;
            rule.is_some()
                && HERO_SKELETON_SHOWN[slot].load(Ordering::Relaxed)
                && absent <= HERO_SKELETON_HIDE_DELAY_FRAMES
        };
        if HERO_SKELETON_SHOWN[slot].swap(shown, Ordering::Relaxed) != shown {
            log_line(format!(
                "[nightfarer] skeleton-bound hero model slot {}: {}",
                slot + 2,
                if shown { "show" } else { "hide" }
            ));
        }
        // record the bound model so its unbind keeps the bone map alive (U1)
        let mgr = PLAYER_MODEL_INS.load(Ordering::Relaxed) as usize;
        if shown && mgr != 0 {
            let model = unsafe { std::ptr::read_unaligned((mgr + 0x28 + (15 + slot) * 8) as *const u64) };
            if model != 0 {
                HERO_SKELETON_MODEL[slot].store(model, Ordering::Relaxed);
            }
        }
    }
    free_deferred_bone_maps();
}

/// Diagnostics (main thread, live player): res entries 8/9 (ChrAsmModelRes+0x30+i*0x48: [+0] id,
/// [+4] requested id, [+0x10] resource) and instances 15/16 (CSChrAsmModelIns+0x28+i*8: model); logged on change.
static HERO_MODEL_STATE: Mutex<[(u32, u32, u64, u64); 2]> = Mutex::new([(0, 0, 0, 0); 2]);
static HERO_ATTACH_LOADED: [AtomicI32; 2] = [AtomicI32::new(-1), AtomicI32::new(-1)];

fn log_hero_model_state(res: u64, ins: u64) {
    if res == 0 || ins == 0 {
        return;
    }
    let Ok(mut last) = HERO_MODEL_STATE.lock() else { return };
    for (slot, idx) in [(0usize, 8usize), (1, 9)] {
        let entry = res as usize + 0x30 + idx * 0x48;
        let id = unsafe { std::ptr::read_unaligned(entry as *const u32) };
        let requested = unsafe { std::ptr::read_unaligned((entry + 4) as *const u32) };
        let resource = unsafe { std::ptr::read_unaligned((entry + 0x10) as *const u64) };
        let model = unsafe { std::ptr::read_unaligned((ins as usize + 0x28 + (15 + slot) * 8) as *const u64) };
        let now = (id, requested, resource, model);
        if last[slot] != now {
            last[slot] = now;
            log_line(format!(
                "[nightfarer] hero res {idx}: id {} requested {} resource {} | ins {} model {}",
                id as i32, requested as i32, if resource != 0 { "set" } else { "null" }, 15 + slot, if model != 0 { "created" } else { "none" }
            ));
        }
    }
}

/// A1: r12 = res index, r13 = ChrAsmModelRes, r14d = param id the loader is about to use.
fn hero_model_load_hook(regs: *mut ilhook::x64::Registers) {
    let regs = unsafe { &mut *regs };
    let slot = match regs.r12 & 0xffff_ffff {
        8 => 0,
        9 => 1,
        _ => return,
    };
    let weapon = HERO_MODEL_WEAPONS[slot].load(Ordering::Relaxed);
    if weapon <= 0 {
        return;
    }
    let res = PLAYER_MODEL_RES.load(Ordering::Relaxed);
    if res == 0 || regs.r13 != res {
        return;
    }
    regs.r14 = weapon as u32 as u64;
    if HERO_MODEL_LOAD_LOGGED[slot].swap(weapon, Ordering::Relaxed) != weapon {
        log_line(format!("[nightfarer] hero model res {} -> weapon {weapon}", 8 + slot));
    }
}

/// A2: rsi = CSChrAsmModelIns, rdi = rsi + ins * 8, rax = &dummy id, r13b = res loaded.
fn hero_model_attach_hook(regs: *mut ilhook::x64::Registers, ins: u64) {
    let regs = unsafe { &mut *regs };
    let slot = (ins - 15) as usize;
    if HERO_MODEL_WEAPONS[slot].load(Ordering::Relaxed) <= 0 {
        return;
    }
    let mgr = PLAYER_MODEL_INS.load(Ordering::Relaxed);
    if mgr == 0 || regs.rsi != mgr || regs.rdi.wrapping_sub(regs.rsi) >> 3 != ins {
        return;
    }
    if HERO_SKELETON_SHOWN[slot].load(Ordering::Relaxed) {
        // keep the instance (r13b untouched) and hand dummy -1 to the tail: 0x9efb1f -> 0x9f5100 skeleton bind
        HERO_SKELETON_DUMMY.store(-1, Ordering::Relaxed);
        HERO_MODEL_DUMMY_USED[slot].store(-1, Ordering::Relaxed);
        regs.rax = &HERO_SKELETON_DUMMY as *const AtomicI32 as u64;
        if !HERO_SKELETON_ATTACH_LOGGED[slot].swap(true, Ordering::Relaxed) {
            log_line(format!("[nightfarer] hero model ins {ins} skeleton-bound (dummy -1, res loaded flag {})", regs.r13 & 0xff));
        }
        return;
    }
    let dummy = &HERO_MODEL_DUMMY_USED[slot];
    dummy.store(hero_model_dummy_now(slot), Ordering::Relaxed);
    if dummy.load(Ordering::Relaxed) < 0 {
        regs.r13 &= !0xff; // hidden: the following `test r13b; je` destroys the instance
    } else {
        regs.rax = dummy as *const AtomicI32 as u64;
    }
    if !HERO_MODEL_ATTACH_LOGGED[slot].swap(true, Ordering::Relaxed) {
        log_line(format!("[nightfarer] hero model ins {ins} attached to dummy {}", dummy.load(Ordering::Relaxed)));
    }
    let loaded = (regs.r13 & 0xff) as i32;
    if HERO_ATTACH_LOADED[slot].swap(loaded, Ordering::Relaxed) != loaded {
        log_line(format!("[nightfarer] hero model ins {ins}: res loaded flag {loaded}"));
    }
}

/// A4: rsi = CSChrAsmModelIns, rdi = rsi + ins * 8, [rsp+0x6C] = follow-character-animation flag.
fn hero_model_anim_follow_hook(regs: *mut ilhook::x64::Registers, ins: u64) {
    let regs = unsafe { &mut *regs };
    let slot = (ins - 15) as usize;
    if HERO_MODEL_WEAPONS[slot].load(Ordering::Relaxed) <= 0 {
        return;
    }
    let mgr = PLAYER_MODEL_INS.load(Ordering::Relaxed);
    if mgr == 0 || regs.rsi != mgr || regs.rdi.wrapping_sub(regs.rsi) >> 3 != ins || regs.rsp == 0 {
        return;
    }
    if HERO_SKELETON_SHOWN[slot].load(Ordering::Relaxed) || HERO_MODEL_NO_FOLLOW[slot].load(Ordering::Relaxed) {
        return; // skeleton-bound (the character skeleton poses it) or static (B87 sheath): vanilla flag 0
    }
    unsafe { std::ptr::write_unaligned((regs.rsp + 0x6C) as *mut u8, 1) };
    if !HERO_ANIM_FOLLOW_LOGGED[slot].swap(true, Ordering::Relaxed) {
        log_line(format!("[nightfarer] hero model ins {ins} follows the character animation"));
    }
}

static HERO_ANIM_FOLLOW_LOGGED: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

/// A3: point jump-table entries 5/6 of the dummy category resolver at existing `mov eax,15/16; ret` code.
fn patch_dummy_category_table(image: usize) {
    let fn_bytes = unsafe { std::slice::from_raw_parts((image + DMY_CATEGORY_FN_RVA) as *const u8, DMY_CATEGORY_FN_BYTES.len()) };
    if fn_bytes != DMY_CATEGORY_FN_BYTES {
        log_line("[nightfarer] dummy category patch skipped: resolver bytes differ (not ER 2.7.2.0?)");
        return;
    }
    let table = (image + DMY_CATEGORY_TABLE_RVA) as *mut u32;
    let entries: Vec<u32> = (0..7).map(|i| unsafe { std::ptr::read_unaligned(table.add(i)) }).collect();
    if entries != DMY_CATEGORY_TABLE_EXPECTED {
        log_line(format!("[nightfarer] dummy category patch skipped: table entries {entries:X?}"));
        return;
    }
    let (Some(ret15), Some(ret16)) = (find_executable_code(image, &[0xb8, 0x0f, 0, 0, 0, 0xc3]), find_executable_code(image, &[0xb8, 0x10, 0, 0, 0, 0xc3])) else {
        log_line("[nightfarer] dummy category patch skipped: no `mov eax,15/16; ret` found");
        return;
    };
    use windows::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};
    let target = unsafe { table.add(5) } as *const std::ffi::c_void;
    let mut old = PAGE_PROTECTION_FLAGS(0);
    if unsafe { VirtualProtect(target, 8, PAGE_READWRITE, &mut old) }.is_err() {
        log_line("[nightfarer] dummy category patch failed: VirtualProtect");
        return;
    }
    unsafe {
        std::ptr::write_unaligned(table.add(5), (ret15 - image) as u32);
        std::ptr::write_unaligned(table.add(6), (ret16 - image) as u32);
    }
    let mut restored = PAGE_PROTECTION_FLAGS(0);
    let _ = unsafe { VirtualProtect(target, 8, old, &mut restored) };
    log_line(format!("[nightfarer] dummy categories 5/6 -> ins 15/16 (code at 0x{:X}/0x{:X})", ret15 - image, ret16 - image));
}

/// First occurrence of `pattern` inside an executable section of the game image.
fn find_executable_code(image: usize, pattern: &[u8]) -> Option<usize> {
    let read_u32 = |a: usize| unsafe { std::ptr::read_unaligned(a as *const u32) };
    let read_u16 = |a: usize| unsafe { std::ptr::read_unaligned(a as *const u16) };
    let nt = image + read_u32(image + 0x3c) as usize;
    let sections = read_u16(nt + 6) as usize;
    let first = nt + 0x18 + read_u16(nt + 0x14) as usize;
    for i in 0..sections {
        let s = first + i * 40;
        let characteristics = read_u32(s + 36);
        if characteristics & 0x2000_0000 == 0 {
            continue; // not IMAGE_SCN_MEM_EXECUTE
        }
        let start = image + read_u32(s + 12) as usize;
        let size = read_u32(s + 8) as usize;
        let bytes = unsafe { std::slice::from_raw_parts(start as *const u8, size) };
        if let Some(pos) = bytes.windows(pattern.len()).position(|w| w == pattern) {
            return Some(start + pos);
        }
    }
    None
}

fn install_hero_model_hooks(image: usize, install: &dyn Fn(usize, &[u8], &str, Box<dyn Fn(*mut ilhook::x64::Registers) + Send + Sync>)) {
    install(HERO_LOAD_HOOK_RVA, &HERO_LOAD_HOOK_BYTES, "hero model load", Box::new(hero_model_load_hook));
    install(HERO_ATTACH_15_RVA, &HERO_ATTACH_BYTES, "hero model attach 15", Box::new(|r| hero_model_attach_hook(r, 15)));
    install(HERO_ATTACH_16_RVA, &HERO_ATTACH_BYTES, "hero model attach 16", Box::new(|r| hero_model_attach_hook(r, 16)));
    install(HERO_ANIM_FOLLOW_15_RVA, &HERO_ANIM_FOLLOW_BYTES, "hero model anim follow 15", Box::new(|r| hero_model_anim_follow_hook(r, 15)));
    install(HERO_ANIM_FOLLOW_16_RVA, &HERO_ANIM_FOLLOW_BYTES, "hero model anim follow 16", Box::new(|r| hero_model_anim_follow_hook(r, 16)));
    GAME_IMAGE.store(image, Ordering::Relaxed);
    let free_ok = verify_bone_map_free(image);
    BONE_MAP_FREE_OK.store(free_ok, Ordering::Relaxed);
    if !free_ok {
        log_line("[nightfarer] skeleton unbind: bone map free bytes differ, kept maps will be leaked");
    }
    install(SKELETON_UNBIND_MAP_RVA, &SKELETON_UNBIND_MAP_BYTES, "skeleton unbind bone map keep-alive", Box::new(skeleton_unbind_map_hook));
    patch_dummy_category_table(image);
}

/// Load timing (diagnostic, Transplantation feat-nr-nightfarers-to-er): logs how long each native loading
/// screen stayed up (title -> world, warps, deaths), from the verified loading-screen flag.
fn note_loading_screen(active: Option<bool>) {
    static SINCE: Mutex<Option<Instant>> = Mutex::new(None);
    let Some(active) = active else { return };
    let Ok(mut since) = SINCE.lock() else { return };
    match (active, since.is_some()) {
        (true, false) => *since = Some(Instant::now()),
        (false, true) => {
            if let Some(start) = since.take() {
                log_line(format!("[perf] loading screen {:.1} s", start.elapsed().as_secs_f32()));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod hero_skeleton_window_tests {
    use super::*;

    #[test]
    fn undertaker_veil_is_skeleton_bound_on_the_trance_rows() {
        assert_eq!(hero_skeleton_rule(880900, 0), Some(&[709000, 709010, 709001, 709011][..]));
        assert_eq!(hero_skeleton_rule(880900, 1), None);
        assert_eq!(hero_skeleton_rule(880800, 0), None);
        // the skill slot loads its model (not HERO_NO_MODEL); it is shown only by the skeleton window
        let entry = HERO_MODEL_DUMMY_TABLE.iter().find(|(m, _, _)| *m == 880900).unwrap();
        assert_eq!((entry.1, entry.2), (-1, -1));
        for (marker, slot, sps) in HERO_MODEL_SKELETON_WINDOW {
            assert!(*slot < 2 && !sps.is_empty());
            assert!(HERO_MODEL_DUMMY_TABLE.iter().any(|(m, s, u)| m == marker && [*s, *u][*slot] != HERO_NO_MODEL));
        }
    }

    #[test]
    fn b88_executor_katana_hangs_on_the_hip_outside_its_windows() {
        let entry = HERO_MODEL_DUMMY_TABLE.iter().find(|(m, _, _)| *m == 880700).unwrap();
        // one model: the katana on dummy 444 (left hip, NR armor point 2454); the B87 model-1 mesh in the ultimate slot is not shown
        assert_eq!((entry.1, entry.2), (444, HERO_NO_MODEL));
        assert_eq!(hero_719_dummy(2454), 444, "NR armor hang point -> GA c0000 444 (B90, edge up)");
        assert!(HERO_MODEL_STATIC_OUTSIDE_719.contains(&(880700, 0)));
        assert!(!HERO_MODEL_STATIC.contains(&(880700, 0)), "the katana follows the character animation in its windows");
        for (marker, slot) in HERO_MODEL_STATIC.iter().chain(HERO_MODEL_STATIC_OUTSIDE_719) {
            assert!(HERO_MODEL_DUMMY_TABLE.iter().any(|(m, s, u)| m == marker && [*s, *u][*slot] != HERO_NO_MODEL));
        }
    }
}
