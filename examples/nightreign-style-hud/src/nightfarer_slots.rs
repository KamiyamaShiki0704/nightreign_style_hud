// Nightfarer skill / ultimate weapon slots (Transplantation feat-nr-nightfarers-to-er, SPEC-NR-103).
//
// NR TAE AttackBehavior/BulletBehavior events may name their weapon "source" 3 (hero skill weapon)
// or 4 (hero ultimate weapon). ER only knows 0/1/2 and treats 3..6 as the left hand. Two hooks in
// the ER 2.7.2.0 event handlers (static RE, build.md B3) turn source 3/4 of the local player into
// hand selectors 10/11, which ER's ChrAsm slot resolver uses as raw slot indices (Arrow3/Bolt3,
// never filled by the ER UI). While a nightfarer role is active this module writes the hero's
// skill/ultimate weapon param IDs into those two slots, so behavior lookup, attack power and
// variation come from the hero weapons. Slot values written by anyone else are left untouched.

const SLOT_SKILL: usize = 10;
const SLOT_ULTIMATE: usize = 11;
/// (role marker, skill weapon, ultimate weapon) — rows added by the Transplantation closure tool.
/// (role marker, skill weapon -> ChrAsm slot 10, ultimate weapon -> slot 11). Guardian added B39.
const NIGHTFARER_SLOT_WEAPONS: &[(i32, i32, i32)] = &[
    (880000, 88900000, 88901000),
    (880100, 88910000, 88911000),
    (880200, 88920000, 88921000),
    (880400, 88940000, 88941000),
    (880300, 88930000, 88931000),
    (880600, 88960000, 88961000),
    (880800, 88980000, 88981000),
    (880500, 88950000, 88951000),
    (880700, 88970000, 88971000), // B87 slot 11 row (variation 8970 for stray source-4 events); its model is not shown since B88
    (880900, 88990000, 88991000),
];

/// build.md B58 (user 2026-11-20: "the Executor katana hits low; its reinforcement should follow the main-hand weapon"):
/// these hero weapons take the reinforcement level of the main-hand weapon. ChrAsm weapon ids carry the level in the last
/// two digits (the engine resolves slot ids through the same lookup as the hands: PlayerIns vfunc +0x228 -> 0x3bea40 raw
/// ChrAsm id -> 0xd57aa0), so slot 10 holds 88970000 + level and the attack uses ReinforceParamWeapon 8000 + level
/// (GA rows 8000-8025: physical x1 -> x2.45, correction x1 -> x1.8). The level is the main weapon's
/// ReinforceParamWeapon.maxReinforceLevel (the smithing-stone equivalent: somber +10 rows say 25).
/// B94 (user 2026-12-09): every hero weapon follows the player's progress instead of the main hand: the level is
/// PlayerGameData.matching_weapon_level (the highest weapon level ever held, smithing-stone scale, the value ER
/// matchmaking uses), or the main-hand level when that is higher. All hero weapon rows use ReinforceParamWeapon
/// type 0 (ER standard, +0..+25); their base and correction were rescaled to NR's end-game ratio (build.md B94).
const HERO_WEAPON_MAX_LEVEL: i32 = 25;
static HERO_WEAPON_LEVEL_LOGGED: AtomicI32 = AtomicI32::new(-1);
/// B94: the Revenant family (BuddyParam 27000000/27100000/27200000) grows like an ER spirit ash: every
/// dopingSpEffect_lv* field points at ER's ash doping row 290000 + PlayerGameData.matchmaking_spirit_ashes_level
/// (the highest ash upgrade held, 0..10), so the native summon applies it whatever level it picks.
const FAMILY_DOPING_BASE: i32 = 290000;
const FAMILY_ASH_MAX_LEVEL: i32 = 10;
static FAMILY_DOPING_APPLIED: AtomicI32 = AtomicI32::new(-1);

/// (highest weapon level 0..25, highest spirit ash level 0..10) from the player's game data.
fn player_progress_levels(player: &PlayerIns) -> (i32, i32) {
    let data = unsafe { player.player_game_data.as_ref() };
    (i32::from(data.matching_weapon_level), i32::from(data.matchmaking_spirit_ashes_level))
}

/// Points the family BuddyParam doping fields at the ash row for `level` (only when the level changes).
fn update_family_doping(level: i32) {
    let level = level.clamp(0, FAMILY_ASH_MAX_LEVEL);
    if FAMILY_DOPING_APPLIED.load(Ordering::Relaxed) == level {
        return;
    }
    let Ok(repository) = (unsafe { SoloParamRepository::instance_mut() }) else { return };
    let doping = FAMILY_DOPING_BASE + level;
    let mut rows = 0;
    for id in REVENANT_BUDDY_PARAM_IDS {
        if let Some(row) = repository.get_mut::<BuddyParam>(id) {
            row.set_doping_sp_effect_lv0(doping);
            row.set_doping_sp_effect_lv1(doping);
            row.set_doping_sp_effect_lv2(doping);
            row.set_doping_sp_effect_lv3(doping);
            row.set_doping_sp_effect_lv4(doping);
            row.set_doping_sp_effect_lv5(doping);
            row.set_doping_sp_effect_lv6(doping);
            row.set_doping_sp_effect_lv7(doping);
            row.set_doping_sp_effect_lv8(doping);
            row.set_doping_sp_effect_lv9(doping);
            row.set_doping_sp_effect_lv10(doping);
            rows += 1;
        }
    }
    if rows == REVENANT_BUDDY_PARAM_IDS.len() {
        FAMILY_DOPING_APPLIED.store(level, Ordering::Relaxed);
        log_line(format!("[nightfarer] revenant family doping -> {doping} (highest spirit ash +{level})"));
    }
}

/// Smithing-stone level (0-25) of the weapon in the main hand (the left one when it is two-handed).
fn main_hand_reinforce_level(player: &PlayerIns) -> i32 {
    let asm = &player.chr_asm;
    let (slot, offset) = match asm.equipment.arm_style {
        eldenring::cs::ChrAsmArmStyle::LeftBothHands => (asm.equipment.selected_slots.left_weapon_slot, 0),
        _ => (asm.equipment.selected_slots.right_weapon_slot, 1),
    };
    if slot > 2 {
        return 0;
    }
    let id = asm.equipment_param_ids[(slot * 2 + offset) as usize];
    if id <= 0 {
        return 0;
    }
    let level = id.rem_euclid(100);
    let Ok(repository) = (unsafe { SoloParamRepository::instance() }) else { return level };
    let Some(weapon) = repository.get::<eldenring::cs::EquipParamWeapon>((id - level) as u32) else { return level };
    let row = i32::from(weapon.reinforce_type_id()) + level;
    if row < 0 {
        return level;
    }
    repository
        .get::<eldenring::cs::ReinforceParamWeapon>(row as u32)
        .map_or(level, |r| i32::from(r.max_reinforce_level()))
}

/// ER 2.7.2.0: AttackBehavior after the Source branch (r12b = source, rsi = selector, r14 = chr).
const ATTACK_SOURCE_HOOK_RVA: usize = 0x426d5f;
const ATTACK_SOURCE_HOOK_BYTES: [u8; 9] = [0x49, 0x8b, 0x06, 0x45, 0x33, 0xc9, 0x44, 0x8b, 0xc6];
/// ER 2.7.2.0: BulletBehavior after the Source branch (r15b = source, rsi = selector, [rdi+0x18] = chr).
const BULLET_SOURCE_HOOK_RVA: usize = 0x42750f;
const BULLET_SOURCE_HOOK_BYTES: [u8; 7] = [0x48, 0x8b, 0x4f, 0x18, 0x44, 0x8b, 0xe6];
/// build.md B67 (H7): ER 2.7.2.0 ThrowAttackBehavior (TAE 304, executions) after the Source branch (0x42c721 reads
/// bpl = source; 0 = default hand, 1 = right, any other = left -2), before GetBehaviorParamId (vfunc+0x320): r14 = chr,
/// ebx = hand selector (also passed as r9d to the throw request 0x440220 -> attack info +0xE4/+0xE8), rsi = payload.
/// NR's 304 maps source 3 to the hero slot (0x416d10), so the a278 executions (source 3) take the stance katana.
/// The 15 moved bytes have no RIP-relative operand; the two branches into the site target its first byte.
const THROW_SOURCE_HOOK_RVA: usize = 0x42c748;
const THROW_SOURCE_HOOK_BYTES: [u8; 15] =
    [0x49, 0x8b, 0x06, 0x45, 0x33, 0xc9, 0x8b, 0x56, 0x04, 0x44, 0x8b, 0xc3, 0x49, 0x8b, 0xce];

/// ER 2.7.2.0 BulletBehavior, after the behavior row lookup and the "can execute" check (diagnostic):
/// [rsp+0xB0] = hand selector, [rsp+0xC8] = behavior id, [rsp+0x58] = BehaviorParam row, r13b = can execute.
const BULLET_BEHAVIOR_CHECK_RVA: usize = 0x4275ba;
const BULLET_BEHAVIOR_CHECK_BYTES: [u8; 7] = [0x48, 0x8b, 0x4f, 0x18, 0x48, 0x8b, 0x11];

static NIGHTFARER_PLAYER_CHR: AtomicUsize = AtomicUsize::new(0);
static NIGHTFARER_SLOTS_ACTIVE: AtomicBool = AtomicBool::new(false);
static INSTALL_NIGHTFARER_SLOT_HOOKS: Once = Once::new();
static SLOT_FOREIGN_LOGGED: AtomicBool = AtomicBool::new(false);
/// True while a hookshot resolve window is open (spawn hook logs the player's bullets then).
static HOOKSHOT_WINDOW_OPEN: AtomicBool = AtomicBool::new(false);

fn nightfarer_source_selector(source: u64) -> Option<u64> {
    match source & 0xff {
        3 => Some(SLOT_SKILL as u64),
        4 => Some(SLOT_ULTIMATE as u64),
        _ => None,
    }
}

fn install_nightfarer_slot_hooks_once() {
    INSTALL_NIGHTFARER_SLOT_HOOKS.call_once(|| {
        let image = Program::current().image().as_ptr() as usize;
        let install = |rva: usize, expected: &[u8], name: &str, callback: Box<dyn Fn(*mut ilhook::x64::Registers) + Send + Sync>| {
            let site = image + rva;
            let actual = unsafe { std::slice::from_raw_parts(site as *const u8, expected.len()) };
            if actual != expected {
                log_line(format!("[nightfarer] {name} hook skipped: bytes at 0x{rva:X} differ (not ER 2.7.2.0?)"));
                return;
            }
            let perf_slot = hook_perf_slot(Box::leak(name.to_string().into_boxed_str()));
            match unsafe {
                ilhook::x64::hook_closure_jmp_back(
                    site,
                    move |regs: *mut ilhook::x64::Registers| {
                        let _perf = HookPerf::new(perf_slot);
                        callback(regs)
                    },
                    ilhook::x64::CallbackOption::None,
                    ilhook::x64::HookFlags::empty(),
                )
            } {
                Ok(hook) => {
                    std::mem::forget(hook);
                    log_line(format!("[nightfarer] {name} hook installed at 0x{rva:X}"));
                }
                Err(error) => log_line(format!("[nightfarer] {name} hook failed: {error:?}")),
            }
        };
        install(ATTACK_SOURCE_HOOK_RVA, &ATTACK_SOURCE_HOOK_BYTES, "attack source", Box::new(attack_source_hook));
        install(BULLET_SOURCE_HOOK_RVA, &BULLET_SOURCE_HOOK_BYTES, "bullet source", Box::new(bullet_source_hook));
        install(THROW_SOURCE_HOOK_RVA, &THROW_SOURCE_HOOK_BYTES, "throw source", Box::new(throw_source_hook));
        install_hero_model_hooks(image, &install);
        install_native_fookshot(&install);
        install(BULLET_BEHAVIOR_CHECK_RVA, &BULLET_BEHAVIOR_CHECK_BYTES, "bullet behavior check (diagnostic)", Box::new(bullet_behavior_check_hook));
    });
}

fn attack_source_hook(regs: *mut ilhook::x64::Registers) {
    if !NIGHTFARER_SLOTS_ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    let regs = unsafe { &mut *regs };
    let player = NIGHTFARER_PLAYER_CHR.load(Ordering::Relaxed) as u64;
    if player != 0 && regs.r14 == player {
        if let Some(selector) = nightfarer_source_selector(regs.r12) {
            regs.rsi = selector;
        }
    }
}

/// build.md B67 (H7): rbx, not only r8: the same hand selector also goes to the throw request.
fn throw_source_hook(regs: *mut ilhook::x64::Registers) {
    if !NIGHTFARER_SLOTS_ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    let regs = unsafe { &mut *regs };
    let player = NIGHTFARER_PLAYER_CHR.load(Ordering::Relaxed) as u64;
    if player == 0 || regs.r14 != player || regs.rsi == 0 {
        return;
    }
    let Some(selector) = nightfarer_source_selector(regs.rbp) else { return };
    regs.rbx = selector;
    let judge = unsafe { std::ptr::read_unaligned((regs.rsi + 4) as *const i32) };
    log_line(format!("[nightfarer] hero-weapon throw event (304, judge {judge}) -> ChrAsm slot {selector}"));
}

fn bullet_source_hook(regs: *mut ilhook::x64::Registers) {
    let regs = unsafe { &mut *regs };
    let player = NIGHTFARER_PLAYER_CHR.load(Ordering::Relaxed) as u64;
    if player == 0 || regs.rdi == 0 {
        return;
    }
    let chr = unsafe { std::ptr::read_unaligned((regs.rdi + 0x18) as *const u64) };
    if chr != player {
        return;
    }
    coop_note_local_bullet_event();
    let Some(selector) = nightfarer_source_selector(regs.r15) else { return };
    if NIGHTFARER_SLOTS_ACTIVE.load(Ordering::Relaxed) {
        regs.rsi = selector;
        SKILL_BULLET_EVENT_MS.store(diag_ms(), Ordering::Relaxed);
        log_line(format!("[nightfarer] hero-weapon bullet event -> ChrAsm slot {selector}"));
    } else {
        log_line(format!("[nightfarer] source {} bullet event while hero slots inactive (no role marker)", regs.r15 & 0xff));
    }
}

fn bullet_behavior_check_hook(regs: *mut ilhook::x64::Registers) {
    let regs = unsafe { &*regs };
    let player = NIGHTFARER_PLAYER_CHR.load(Ordering::Relaxed) as u64;
    if player == 0 || regs.rdi == 0 || regs.rsp == 0 {
        return;
    }
    let chr = unsafe { std::ptr::read_unaligned((regs.rdi + 0x18) as *const u64) };
    if chr != player {
        return;
    }
    let read_i32 = |off: u64| unsafe { std::ptr::read_unaligned((regs.rsp + off) as *const i32) };
    let selector = read_i32(0xB0);
    if selector != SLOT_SKILL as i32 && selector != SLOT_ULTIMATE as i32 {
        return;
    }
    let behavior = read_i32(0xC8);
    let row = unsafe { std::ptr::read_unaligned((regs.rsp + 0x58) as *const u64) };
    log_line(format!(
        "[nightfarer] bullet behavior: selector {selector} -> behavior {behavior}, row {}, can execute {}",
        if row != 0 { "found" } else { "missing" },
        regs.r13 & 0xff
    ));
}

/// Per frame before behavior: publish the player pointer and keep the hero weapons in slots 10/11.
fn update_nightfarer_slots(player: &mut PlayerIns) {
    install_nightfarer_slot_hooks_once();
    NIGHTFARER_PLAYER_CHR.store(&player.chr_ins as *const _ as usize, Ordering::Relaxed);
    NIGHTFARER_PLAYER_HANDLE.store(field_ins_handle_raw(player.chr_ins.field_ins_handle), Ordering::Relaxed);
    let active = NIGHTFARER_SLOT_WEAPONS
        .iter()
        .find(|(marker, _, _)| chr_has_speffect(&player.chr_ins, *marker))
        .copied();
    // build.md B72: nightfarer_debug.ini hero_models=0 (live) keeps the hero weapon models unloaded
    update_hero_models(player, if revenant_cleanup::live_off("hero_models") { None } else { active });
    update_executor_moveset(player);
    let (matching_level, ash_level) = player_progress_levels(player);
    let main_level = main_hand_reinforce_level(player);
    let hero_level = matching_level.max(main_level).clamp(0, HERO_WEAPON_MAX_LEVEL);
    if active.is_some_and(|(marker, _, _)| marker == 880500) {
        update_family_doping(ash_level);
    }
    let ids = &mut player.chr_asm.equipment_param_ids;
    // B58: a hero weapon may carry a reinforcement level (+0..+25 in the last two digits, like any ChrAsm weapon id).
    let ours = |v: i32| {
        let base = v - v.rem_euclid(100);
        v > 0 && NIGHTFARER_SLOT_WEAPONS.iter().any(|(_, s, u)| base == *s || base == *u)
    };
    match active {
        Some((_, skill, ultimate)) => {
            for (slot, base) in [(SLOT_SKILL, skill), (SLOT_ULTIMATE, ultimate)] {
                let weapon = if base > 0 {
                    if slot == SLOT_SKILL && HERO_WEAPON_LEVEL_LOGGED.swap(base + hero_level, Ordering::Relaxed) != base + hero_level {
                        log_line(format!(
                            "[nightfarer] hero weapons +{hero_level} (highest weapon level {matching_level}, main hand {main_level}; spirit ash +{ash_level})"
                        ));
                    }
                    base + hero_level
                } else {
                    base
                };
                if ids[slot] == -1 || ids[slot] == 0 || ours(ids[slot]) {
                    ids[slot] = weapon;
                } else if !SLOT_FOREIGN_LOGGED.swap(true, Ordering::Relaxed) {
                    log_line(format!("[nightfarer] ChrAsm slot {slot} holds {} (not ours), hero weapon not written", ids[slot]));
                }
            }
            NIGHTFARER_SLOTS_ACTIVE.store(true, Ordering::Relaxed);
        }
        None => {
            for slot in [SLOT_SKILL, SLOT_ULTIMATE] {
                if ours(ids[slot]) {
                    ids[slot] = -1;
                }
            }
            NIGHTFARER_SLOTS_ACTIVE.store(false, Ordering::Relaxed);
        }
    }
}

/// Hookshot claw bullets: NR's claw hits (6000/6030) and pulls (6005/6035) are attacks on the claw
/// model's dummy 5100, which ER cannot host. The a900 TAE fires them as BulletBehavior events (source 3,
/// skill weapon, behaviors 6089000xx) whose bullets 8899000xx carry the original NR attacks; the hit
/// attack also carries 883121 with damage level 2, so c9997.hks answers 883122/883123 and the resolver
/// emits 883124/883125. The engine aims these bullets at the lock-on target; while the player aims at
/// an enemy without locking on, the spawn hook (damage.rs) points them at that enemy instead.
const HOOKSHOT_CLAW_BULLETS: [i32; 4] = [889900000, 889900030, 889900005, 889900035];

/// Raw FieldInsHandle of the local player (published per frame) and of the enemy the hookshot aims at (0 = none).
static NIGHTFARER_PLAYER_HANDLE: AtomicU64 = AtomicU64::new(0);
static HOOKSHOT_AIM_ENEMY: AtomicU64 = AtomicU64::new(0);

fn field_ins_handle_raw(handle: FieldInsHandle) -> u64 {
    unsafe { std::mem::transmute::<FieldInsHandle, u64>(handle) }
}

fn publish_hookshot_aim(target: Option<FieldInsHandle>) {
    HOOKSHOT_AIM_ENEMY.store(target.map(field_ins_handle_raw).unwrap_or(0), Ordering::Relaxed);
}

/// Called from the bullet spawn hook before anything else: points the local player's claw bullets at
/// the aimed enemy. Returns true for claw bullets (the multi-lock logic must not retarget them).
/// Milliseconds since the first call (diagnostic clock shared by hooks).
fn diag_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

static SKILL_BULLET_EVENT_MS: AtomicU64 = AtomicU64::new(0);

fn route_hookshot_claw_bullet(spawn_data: usize, bullet_id: i32) -> bool {
    let owner = unsafe { std::ptr::read_unaligned((spawn_data + BULLET_SPAWN_OWNER_OFFSET) as *const u64) };
    let player = NIGHTFARER_PLAYER_HANDLE.load(Ordering::Relaxed);
    let since = diag_ms().wrapping_sub(SKILL_BULLET_EVENT_MS.load(Ordering::Relaxed));
    if SKILL_BULLET_EVENT_MS.load(Ordering::Relaxed) != 0 && since < 1500 {
        log_line(format!("[nightfarer] bullet {bullet_id} spawned {since} ms after a skill-weapon bullet event (owner {owner:#x}, player {player:#x})"));
    }
    if !HOOKSHOT_CLAW_BULLETS.contains(&bullet_id) {
        if player != 0 && owner == player && HOOKSHOT_WINDOW_OPEN.load(Ordering::Relaxed) {
            log_line(format!("[nightfarer] player bullet {bullet_id} spawned during the hookshot window"));
        }
        return false;
    }
    let aim = HOOKSHOT_AIM_ENEMY.load(Ordering::Relaxed);
    // TAE weapon-behavior bullets do not carry the player as owner (multi-lock handles the same case);
    // claw bullet ids are this module's own, so any spawn while the local hero slots are active counts.
    // B68: in a co-op session the slot flag alone no longer claims it (another player's claw spawns here too).
    let mine = player != 0
        && (owner == player
            || (NIGHTFARER_SLOTS_ACTIVE.load(Ordering::Relaxed) && coop_allow_unowned_bullet("claw", bullet_id)));
    if mine && aim != 0 {
        unsafe { std::ptr::write_unaligned((spawn_data + BULLET_SPAWN_TARGET_OFFSET) as *mut u64, aim) };
    }
    if mine {
        CLAW_SPAWNS.fetch_add(1, Ordering::Relaxed);
        log_line(format!(
            "[nightfarer] claw bullet {bullet_id} spawned (owner {}), target {}",
            if owner == player { "player" } else { "not the player handle" },
            if aim != 0 { "aimed enemy" } else { "engine (lock-on or none)" }
        ));
    }
    true
}

static CLAW_SPAWNS: AtomicU32 = AtomicU32::new(0);

/// Diagnostics and fallback for one hookshot resolve window (883120): records whether the aimed enemy
/// was hit by a claw bullet. c9997.hks normally answers the hit with 883122/883123; if the hit is seen
/// but no answer arrives within HOOKSHOT_ANSWER_WAIT_SECS, the size of the enemy decides (light -> pull).
const HOOKSHOT_ANSWER_WAIT_SECS: f32 = 0.3;
const HOOKSHOT_LIGHT_MAX_HEIGHT: f32 = 2.4;
const HOOKSHOT_LIGHT_MAX_RADIUS: f32 = 0.8;
/// SpEffects a claw bullet leaves on its target: probe flag, HKS answers, NR charge and bleed rows.
const HOOKSHOT_HIT_MARKERS: [i32; 5] = [883121, 883122, 883123, 889100003, 889100004];

struct HookshotWatch {
    target: Option<FieldInsHandle>,
    hit_at: Option<Instant>,
    spawns_before: u32,
}

static HOOKSHOT_WATCH: Mutex<Option<HookshotWatch>> = Mutex::new(None);

fn hookshot_watch_begin(target: Option<FieldInsHandle>) {
    HOOKSHOT_WINDOW_OPEN.store(true, Ordering::Relaxed);
    log_line(format!("[nightfarer] hookshot window open, aimed enemy {}", target.is_some()));
    if let Ok(mut watch) = HOOKSHOT_WATCH.lock() {
        *watch = Some(HookshotWatch { target, hit_at: None, spawns_before: CLAW_SPAWNS.load(Ordering::Relaxed) });
    }
}

fn hookshot_watch_end(resolved: bool) {
    let Ok(mut watch) = HOOKSHOT_WATCH.lock() else { return };
    let Some(w) = watch.take() else { return };
    HOOKSHOT_WINDOW_OPEN.store(false, Ordering::Relaxed);
    if !resolved {
        let spawns = CLAW_SPAWNS.load(Ordering::Relaxed).wrapping_sub(w.spawns_before);
        log_line(format!(
            "[nightfarer] hookshot window ended without result: aimed enemy {}, claw bullets {spawns}, hit seen {}",
            w.target.is_some(),
            w.hit_at.is_some()
        ));
    }
}

/// Per frame while the window is open and unresolved.
fn hookshot_watch_fallback(world_chr_man: &WorldChrMan) -> Option<(FieldInsHandle, WylderHookshotNativeResult)> {
    let Ok(mut guard) = HOOKSHOT_WATCH.lock() else { return None };
    let w = guard.as_mut()?;
    let handle = w.target?;
    let chr = world_chr_man.chr_ins_by_handle(&handle)?;
    if w.hit_at.is_none() && HOOKSHOT_HIT_MARKERS.iter().any(|sp| chr_has_speffect(chr, *sp)) {
        w.hit_at = Some(Instant::now());
        log_line("[nightfarer] claw hit seen on the aimed enemy");
    }
    let hit_at = w.hit_at?;
    if hit_at.elapsed().as_secs_f32() < HOOKSHOT_ANSWER_WAIT_SECS {
        return None;
    }
    let physics = chr.modules.as_ref().physics.as_ref();
    let height = physics.chr_hit_height.max(physics.hit_height);
    let radius = physics.chr_hit_radius.max(physics.hit_radius);
    let light = height.is_finite()
        && radius.is_finite()
        && height <= HOOKSHOT_LIGHT_MAX_HEIGHT
        && radius <= HOOKSHOT_LIGHT_MAX_RADIUS;
    log_line(format!(
        "[nightfarer] no HKS answer, size fallback: height {height:.2} radius {radius:.2} -> {}",
        if light { "pull" } else { "go to" }
    ));
    Some((handle, if light { WylderHookshotNativeResult::PullEnemy } else { WylderHookshotNativeResult::PullToEnemy }))
}

/// Hookshot pull: after PullEnemy the NR pull attack (knockback -3) only staggers and yanks the enemy a
/// little; NR drags light enemies in with the claw wire. While the pull window 883128 is on, move the
/// enemy towards a point 1.5 m in front of the player at a fixed speed.
const HOOKSHOT_PULL_SPEED: f32 = 28.0;
const HOOKSHOT_PULL_STOP: f32 = 1.5;
const HOOKSHOT_PULL_TIMEOUT_SECS: f32 = 3.0;
const SP_HOOKSHOT_PULL_WINDOW: i32 = 883128;

struct HookshotPull {
    target: FieldInsHandle,
    started: Instant,
    last: Instant,
    window_seen: bool,
}

static HOOKSHOT_PULL: Mutex<Option<HookshotPull>> = Mutex::new(None);

fn begin_hookshot_pull(target: FieldInsHandle) {
    let now = Instant::now();
    if let Ok(mut pull) = HOOKSHOT_PULL.lock() {
        *pull = Some(HookshotPull { target, started: now, last: now, window_seen: false });
    }
    log_line(format!("[nightfarer] hookshot pull begin {target:?}"));
}

fn update_hookshot_pull(world_chr_man: &mut WorldChrMan) {
    let Ok(mut guard) = HOOKSHOT_PULL.lock() else { return };
    let Some(pull) = guard.as_mut() else { return };
    let now = Instant::now();
    let dt = (now - pull.last).as_secs_f32().clamp(0.0, 0.1);
    pull.last = now;
    let Some(player) = world_chr_man.main_player.as_ref() else {
        *guard = None;
        return;
    };
    let window = chr_has_speffect(&player.chr_ins, SP_HOOKSHOT_PULL_WINDOW);
    let player_pos = player.chr_ins.modules.as_ref().physics.as_ref().position;
    if window {
        pull.window_seen = true;
    }
    let expired = (now - pull.started).as_secs_f32() > HOOKSHOT_PULL_TIMEOUT_SECS;
    if expired || (pull.window_seen && !window) {
        log_line(format!("[nightfarer] hookshot pull end (expired {expired})"));
        *guard = None;
        return;
    }
    if !window {
        return;
    }
    let target = pull.target;
    let Some(chr) = world_chr_man.chr_ins_by_handle_mut(&target) else {
        *guard = None;
        return;
    };
    let physics = chr.modules.as_mut().physics.as_mut();
    let p = physics.position;
    let d = [player_pos.0 - p.0, player_pos.1 - p.1, player_pos.2 - p.2];
    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if !dist.is_finite() || dist <= HOOKSHOT_PULL_STOP {
        return;
    }
    let step = (HOOKSHOT_PULL_SPEED * dt).min(dist - HOOKSHOT_PULL_STOP) / dist;
    physics.position = HavokPosition(p.0 + d[0] * step, p.1 + d[1] * step, p.2 + d[2] * step, p.3);
    physics.chr_proxy_pos_update_requested = true;
}

/// The engine's lock-on point of a character (ChrIns::lock_on_target_position, where the native lock
/// reticle sits) when it is plausible; otherwise the HUD body-marker estimate.
fn hookshot_lock_world_point(chr: &ChrIns) -> fromsoftware_shared::F32Vector4 {
    let base = chr.chr_ctrl.as_ref().model_matrix.3;
    let p = chr.lock_on_target_position;
    let lift = p.1 - base.1;
    let horizontal = ((p.0 - base.0).powi(2) + (p.2 - base.2).powi(2)).sqrt();
    if p.0.is_finite() && p.1.is_finite() && p.2.is_finite() && (0.2..=18.0).contains(&lift) && horizontal <= 4.0 {
        fromsoftware_shared::F32Vector4(p.0, p.1, p.2, 1.0)
    } else {
        recluse_body_marker_position(chr)
    }
}

/// Screen position of the hookshot point (Wylder skill lock UI).
fn hookshot_target_screen_pos(chr: &ChrIns) -> Option<[f32; 2]> {
    let camera = unsafe { CSCamera::instance() }.ok()?;
    project_lock_on_position(hookshot_lock_world_point(chr), camera.pers_cam_1.as_ref())
}

/// Havok-space hookshot point for steering.
fn hookshot_lock_point(chr: &ChrIns) -> HavokPosition {
    let lock = hookshot_lock_world_point(chr);
    let w = chr.modules.as_ref().physics.as_ref().position.3;
    HavokPosition(lock.0, lock.1, lock.2, w)
}

/// Frame-time statistics, logged every 10 s: game frame rate (pre-behavior task cadence), cost of the
/// HUD render callback and of this DLL's pre-behavior work. Answers "does this DLL cost frames".
struct PerfStats {
    window_start: Instant,
    last_frame: Option<Instant>,
    frames: u32,
    max_frame_ms: f32,
    render_us: u64,
    render_max_us: u64,
    renders: u32,
    pre_us: u64,
    pre_max_us: u64,
}

static PERF: Mutex<Option<PerfStats>> = Mutex::new(None);

/// Frames at least this long are logged individually (the 10 s summary still reports the longest one).
const PERF_HITCH_MS: f32 = 120.0;

fn perf_record(kind: u8, elapsed: std::time::Duration) {
    // build.md B85: frame statistics and hitch lines only with `perf=1`
    if !*HOOK_PERF_ON {
        return;
    }
    let Ok(mut guard) = PERF.lock() else { return };
    let now = Instant::now();
    let p = guard.get_or_insert_with(|| PerfStats {
        window_start: now,
        last_frame: None,
        frames: 0,
        max_frame_ms: 0.0,
        render_us: 0,
        render_max_us: 0,
        renders: 0,
        pre_us: 0,
        pre_max_us: 0,
    });
    let us = elapsed.as_micros() as u64;
    if kind == 0 {
        if let Some(last) = p.last_frame {
            let gap_ms = (now - last).as_secs_f32() * 1000.0;
            p.max_frame_ms = p.max_frame_ms.max(gap_ms);
            // build.md B64: a long frame is logged at once, so it lands right after the events of that frame
            // (the 10 s summary alone cannot tell a replay clone's creation / release / destruction apart).
            if gap_ms >= PERF_HITCH_MS {
                log_line(format!("[perf] hitch {gap_ms:.0} ms between two game frames"));
            }
        }
        p.last_frame = Some(now);
        p.frames += 1;
        p.pre_us += us;
        p.pre_max_us = p.pre_max_us.max(us);
    } else {
        p.renders += 1;
        p.render_us += us;
        p.render_max_us = p.render_max_us.max(us);
    }
    let span = (now - p.window_start).as_secs_f32();
    if span >= 10.0 {
        log_line(format!(
            "[perf] game {:.1} fps (longest frame {:.1} ms); hud render avg {} us max {} us; pre-behavior avg {} us max {} us",
            p.frames as f32 / span,
            p.max_frame_ms,
            p.render_us / u64::from(p.renders.max(1)),
            p.render_max_us,
            p.pre_us / u64::from(p.frames.max(1)),
            p.pre_max_us,
        ));
        if let Some(line) = hook_perf_summary(u64::from(p.frames)) {
            log_line(line);
        }
        if let Some(line) = phase_summary(u64::from(p.frames)) {
            log_line(line);
        }
        *p = PerfStats {
            window_start: now,
            last_frame: p.last_frame,
            frames: 0,
            max_frame_ms: 0.0,
            render_us: 0,
            render_max_us: 0,
            renders: 0,
            pre_us: 0,
            pre_max_us: 0,
        };
    }
}

/// Times a scope and records it on drop (0 = pre-behavior task, 1 = HUD render).
struct PerfScope(u8, Instant);

impl PerfScope {
    fn new(kind: u8) -> Self {
        Self(kind, Instant::now())
    }
}

impl Drop for PerfScope {
    fn drop(&mut self) {
        perf_record(self.0, self.1.elapsed());
    }
}
