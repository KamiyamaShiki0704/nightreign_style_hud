static CAMERA_DIRECTED_LAST_POSITION: LazyLock<Mutex<Option<HavokPosition>>> =
    LazyLock::new(|| Mutex::new(None));

#[derive(Clone, Copy)]
struct HudSnapshot {
    role: Role,
    skill_layers: [f32; 2],
    skill_ready: bool,
    skill_top_down: bool,
    skill_count: Option<usize>,
    wylder_skill_lock_active: bool,
    wylder_skill_lock_has_target: bool,
    wylder_skill_lock_pos: Option<[f32; 2]>,
    wylder_skill_lock_scale: f32,
    ironeye_precision_aiming: bool,
    standalone_precision_aiming: bool,
    precision_calibration_aiming: bool,
    ironeye_weakness_marks: [IroneyeWeaknessSnapshot; IRONEYE_WEAKNESS_MAX_TARGETS],
    ironeye_weakness_bursts: [IroneyeWeaknessBurstSnapshot; IRONEYE_WEAKNESS_MAX_BURSTS],
    recluse_elements: [Option<RecluseElement>; 3],
    recluse_ready_magic: Option<usize>,
    recluse_lock_element: Option<RecluseElement>,
    recluse_lock_pos: Option<[f32; 2]>,
    recluse_lock_debug_points: LockDebugPoints,
    recluse_nearby_marks: [Option<(RecluseElement, [f32; 2])>; RECLUSE_MARK_MAX_TARGETS],
    recluse_blood_debug: RecluseBloodDebug,
    scholar_observing: bool,
    scholar_targets: [ScholarTargetSnapshot; SCHOLAR_SCAN_MAX_TARGETS],
    scholar_damage_numbers: [ScholarDamageNumberSnapshot; SCHOLAR_DAMAGE_NUMBER_MAX],
    scholar_debug: ScholarScanDebug,
    revenant_summons: [RevenantSummonSnapshot; REVENANT_SUMMON_COUNT],
    revenant_skill_move_hud: bool,
    revenant_effect_mask: u8,
    revenant_active_summon: Option<usize>,
    revenant_buddy_count: usize,
    revenant_active_handle_container: u32,
    revenant_active_handle_index: u32,
    revenant_active_npc_id: i32,
    undertaker_normal_skill_buff: bool,
    undertaker_enhanced_skill_buff: bool,
    ultimate_progress: f32,
    ultimate_ready: bool,
    ultimate_top_down: bool,
    hud_solid: bool,
    undertaker_free_ultimate_active: bool,
    executor_ultimate_active: bool,
}

#[derive(Clone, Copy, Default)]
struct ResurrectionAccumulationSnapshot {
    active: bool,
    progress: f32,
}

#[derive(Clone, Copy, Default)]
struct TeammateResurrectionAccumulationSnapshot {
    progress: f32,
    screen_pos: [f32; 2],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WylderHookshotNativeResult {
    PullEnemy,
    PullToEnemy,
    /// Aimed at map geometry (no enemy): fly to the aimed point. Added for the NR port
    /// (Transplantation feat-nr-nightfarers-to-er): NR env(412) == 11.
    PullToMap,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WylderSkillLockTargetKind {
    Enemy(FieldInsHandle),
    Map,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct WylderSkillLockTarget {
    kind: WylderSkillLockTargetKind,
    screen_pos: [f32; 2],
    world_pos: HavokPosition,
    distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum WylderHookshotMovementDestination {
    Enemy(FieldInsHandle),
    Point(HavokPosition),
}

impl WylderHookshotMovementDestination {
    fn stop_distance(self) -> f32 {
        match self {
            Self::Enemy(_) => WYLDER_HOOKSHOT_STOP_ENEMY_DISTANCE,
            Self::Point(_) => WYLDER_HOOKSHOT_STOP_MAP_DISTANCE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct WylderHookshotCapsule {
    height: f32,
    radius: f32,
}

fn wylder_hookshot_capsule_from_values(
    chr_hit_height: f32,
    chr_hit_radius: f32,
    hit_height: f32,
    hit_radius: f32,
) -> Option<WylderHookshotCapsule> {
    let valid = |height: f32, radius: f32| {
        height.is_finite()
            && radius.is_finite()
            && (WYLDER_HOOKSHOT_CAPSULE_MIN_HEIGHT..=WYLDER_HOOKSHOT_CAPSULE_MAX_HEIGHT)
                .contains(&height)
            && (WYLDER_HOOKSHOT_CAPSULE_MIN_RADIUS..=WYLDER_HOOKSHOT_CAPSULE_MAX_RADIUS)
                .contains(&radius)
    };
    if valid(chr_hit_height, chr_hit_radius) {
        return Some(WylderHookshotCapsule {
            height: chr_hit_height,
            radius: chr_hit_radius,
        });
    }
    valid(hit_height, hit_radius).then_some(WylderHookshotCapsule {
        height: hit_height,
        radius: hit_radius,
    })
}

fn wylder_hookshot_chr_capsule(chr: &ChrIns) -> Option<WylderHookshotCapsule> {
    let physics = chr.modules.as_ref().physics.as_ref();
    wylder_hookshot_capsule_from_values(
        physics.chr_hit_height,
        physics.chr_hit_radius,
        physics.hit_height,
        physics.hit_radius,
    )
}

fn wylder_hookshot_capsules_touch(
    player_position: HavokPosition,
    player_capsule: WylderHookshotCapsule,
    target_position: HavokPosition,
    target_capsule: WylderHookshotCapsule,
) -> bool {
    if !havok_position_is_finite(&player_position)
        || !havok_position_is_finite(&target_position)
    {
        return false;
    }

    let dx = player_position.0 - target_position.0;
    let dz = player_position.2 - target_position.2;
    let horizontal_limit =
        player_capsule.radius + target_capsule.radius + WYLDER_HOOKSHOT_STOP_CAPSULE_MARGIN;
    let vertical_limit = (player_capsule.height + target_capsule.height) * 0.5
        + WYLDER_HOOKSHOT_STOP_VERTICAL_MARGIN;
    dx * dx + dz * dz <= horizontal_limit * horizontal_limit
        && (player_position.1 - target_position.1).abs() <= vertical_limit
}

fn wylder_hookshot_close_enough(
    destination: WylderHookshotMovementDestination,
    player_position: HavokPosition,
    target_position: HavokPosition,
    player_capsule: Option<WylderHookshotCapsule>,
    target_capsule: Option<WylderHookshotCapsule>,
) -> bool {
    match (destination, player_capsule, target_capsule) {
        (
            WylderHookshotMovementDestination::Enemy(_),
            Some(player_capsule),
            Some(target_capsule),
        ) => wylder_hookshot_capsules_touch(
            player_position,
            player_capsule,
            target_position,
            target_capsule,
        ),
        _ => distance_havok(player_position, target_position) <= destination.stop_distance(),
    }
}

struct WylderHookshotMovementStopDetector {
    active: bool,
    destination: Option<WylderHookshotMovementDestination>,
    started_at: Option<Instant>,
    start_position: Option<HavokPosition>,
    previous_position: Option<HavokPosition>,
    initial_distance: f32,
    closest_distance: f32,
    emitted: bool,
}

impl Default for WylderHookshotMovementStopDetector {
    fn default() -> Self {
        Self {
            active: false,
            destination: None,
            started_at: None,
            start_position: None,
            previous_position: None,
            initial_distance: f32::INFINITY,
            closest_distance: f32::INFINITY,
            emitted: false,
        }
    }
}

impl WylderHookshotMovementStopDetector {
    fn begin(
        &mut self,
        destination: Option<WylderHookshotMovementDestination>,
        player_position: HavokPosition,
        now: Instant,
    ) {
        *self = Self {
            active: true,
            destination,
            started_at: Some(now),
            start_position: Some(player_position),
            previous_position: Some(player_position),
            initial_distance: f32::INFINITY,
            closest_distance: f32::INFINITY,
            emitted: false,
        };
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn set_destination_if_missing(
        &mut self,
        destination: Option<WylderHookshotMovementDestination>,
        player_position: HavokPosition,
        now: Instant,
    ) {
        if self.destination.is_some() || destination.is_none() {
            return;
        }
        self.destination = destination;
        self.started_at = Some(now);
        self.start_position = Some(player_position);
        self.previous_position = Some(player_position);
        self.initial_distance = f32::INFINITY;
        self.closest_distance = f32::INFINITY;
    }

    fn sample(
        &mut self,
        player_position: HavokPosition,
        target_position: Option<HavokPosition>,
        player_capsule: Option<WylderHookshotCapsule>,
        target_capsule: Option<WylderHookshotCapsule>,
        now: Instant,
    ) -> bool {
        if !self.active || self.emitted {
            return false;
        }
        let Some(destination) = self.destination else {
            return false;
        };
        let Some(target_position) = target_position.filter(havok_position_is_finite) else {
            return false;
        };
        if !havok_position_is_finite(&player_position) {
            return false;
        }

        let distance = distance_havok(player_position, target_position);
        if !distance.is_finite() {
            return false;
        }
        if !self.initial_distance.is_finite() {
            self.initial_distance = distance;
            self.closest_distance = distance;
        }

        let travelled = self
            .start_position
            .map(|start| distance_havok(start, player_position))
            .unwrap_or(0.0);
        let crossed_target_plane = self.previous_position.is_some_and(|previous| {
            dot_from_target(previous, player_position, target_position) <= 0.0
        });
        let approached = self.closest_distance
            <= self.initial_distance - WYLDER_HOOKSHOT_STOP_MIN_APPROACH_DISTANCE;
        let rebounded = approached
            && distance >= self.closest_distance + WYLDER_HOOKSHOT_STOP_REBOUND_DISTANCE;

        self.closest_distance = self.closest_distance.min(distance);
        self.previous_position = Some(player_position);

        let elapsed = self
            .started_at
            .map(|started| now.saturating_duration_since(started).as_secs_f32())
            .unwrap_or(0.0);
        let close_enough = wylder_hookshot_close_enough(
            destination,
            player_position,
            target_position,
            player_capsule,
            target_capsule,
        );
        let passed_destination = travelled >= WYLDER_HOOKSHOT_STOP_MIN_TRAVEL_DISTANCE
            && (crossed_target_plane || rebounded);
        if elapsed < WYLDER_HOOKSHOT_STOP_GRACE_SECONDS
            || (!close_enough && !passed_destination)
        {
            return false;
        }

        self.emitted = true;
        true
    }
}

#[derive(Default)]
struct WylderHookshotNativeResolver {
    active: bool,
    result: Option<WylderHookshotNativeResult>,
}

impl WylderHookshotNativeResolver {
    fn is_resolved(&self) -> bool {
        self.active && self.result.is_some()
    }

    fn update(
        &mut self,
        active: bool,
        enemy_result: Option<WylderHookshotNativeResult>,
    ) -> Option<WylderHookshotNativeResult> {
        if !active {
            *self = Self::default();
            return None;
        }
        if !self.active {
            self.active = true;
            self.result = None;
        }
        if self.result.is_some() {
            return None;
        }

        if let Some(result) = enemy_result {
            self.result = Some(result);
            return Some(result);
        }
        None
    }
}

struct ChargeState {
    role: Option<Role>,
    skill_layers: [f32; 2],
    ultimate: f32,
    /// build.md B70: meters of the last active role, given back when the same role returns (death, reload, loading).
    saved_meters: Option<(Role, [f32; 2], f32)>,
    /// build.md B72: last cleanup of the role outputs while no role is active.
    role_outputs_cleared_at: Option<Instant>,
    last_update: Instant,
    last_skill_consume: Instant,
    last_recluse_absorb: Instant,
    last_hit_gain: Instant,
    last_kill_gain: Instant,
    last_critical_gain: Instant,
    last_ultimate_discount: Instant,
    last_damage_log: Instant,
    undertaker_buff_end: Option<Instant>,
    undertaker_buff_duration: f32,
    /// build.md B58: start of the running trance buff and the raw skill press-edge count at that time.
    undertaker_buff_start: Instant,
    undertaker_press_mark: u64,
    /// build.md B67: ultimate charge the hits of the running trance would give (NR CSChrTransModule tier amount).
    undertaker_trance_charge: f32,
    undertaker_tier2_applied: bool,
    undertaker_auto_end_pending: bool,
    undertaker_free_ultimate_end: Option<Instant>,
    /// build.md B68: last 880021 of the local Undertaker (guard against its own 709300 broadcast).
    undertaker_last_own_ultimate: Option<Instant>,
    executor_transform_end: Option<Instant>,
    executor_auto_end_pending: bool,
    recluse_elements: [Option<RecluseElement>; 3],
    recluse_ready_magic: Option<usize>,
    recluse_lock_element: Option<RecluseElement>,
    recluse_lock_damage_module: Option<usize>,
    recluse_lock_pos: Option<[f32; 2]>,
    recluse_lock_debug_points: LockDebugPoints,
    ironeye_weakness_marks: HashMap<FieldInsHandle, IroneyeWeaknessMark>,
    ironeye_weakness_bursts: Vec<IroneyeWeaknessBurst>,
    ironeye_ult_poison: IroneyeUltPoison,
    scholar_targets: HashMap<FieldInsHandle, ScholarTargetState>,
    scholar_observing: bool,
    scholar_debug: ScholarScanDebug,
    scholar_sympathy_hp: HashMap<FieldInsHandle, i32>,
    scholar_damage_numbers: Vec<ScholarDamageNumber>,
    scholar_native_damage_ignores: HashMap<FieldInsHandle, (i32, Instant)>,
    scholar_enemy_effect_targets: Vec<FieldInsHandle>,
    /// build.md B80: enemies that got the relic damage-over-time 7036401 for their current link.
    scholar_link_dotted: Vec<FieldInsHandle>,
    /// build.md B80: animation-start triggers of relic effects.
    relic_triggers: RelicTriggers,
    executor_deflect: ExecutorDeflectPoise,
    duchess_snapshots: HashMap<usize, DuchessReplaySnapshot>,
    duchess_pending: Vec<PendingDuchessHit>,
    recluse_blood_brands: HashMap<FieldInsHandle, RecluseBloodBrand>,
    recluse_blood_pending_damage: Vec<RecluseBloodDamageEvent>,
    recluse_blood_debug: RecluseBloodDebug,
    recluse_blood_fixed_fp_accumulator: f32,
    recluse_outputs_clear_at: Option<Instant>,
    recluse_map_refresh_cleanup_pending: bool,
    wylder_skill_lock_active: bool,
    wylder_skill_lock_has_target: bool,
    wylder_skill_lock_pos: Option<[f32; 2]>,
    wylder_skill_lock_scale: f32,
    wylder_hookshot_aim_target: Option<WylderSkillLockTarget>,
    wylder_hookshot_native: WylderHookshotNativeResolver,
    wylder_hookshot_target: Option<FieldInsHandle>,
    wylder_hookshot_movement_stop: WylderHookshotMovementStopDetector,
    revenant_skill_move_hud: bool,
    revenant_active_summon: Option<usize>,
    revenant_effect_mask: u8,
    revenant_summon_hp: [f32; REVENANT_SUMMON_COUNT],
    revenant_summon_handles: [Option<FieldInsHandle>; REVENANT_SUMMON_COUNT],
    revenant_summon_effect_seen: [bool; REVENANT_SUMMON_COUNT],
    revenant_summon_death_locked: [bool; REVENANT_SUMMON_COUNT],
    revenant_summon_restore_timer: [f32; REVENANT_SUMMON_COUNT],
    revenant_buddy_count: usize,
    revenant_known_buddy_handles: Vec<FieldInsHandle>,
    revenant_bind_baseline: Vec<FieldInsHandle>,
    revenant_pending_summon_bind: Option<usize>,
    /// B88: a family trigger while another summon (spirit ash) was out only recalls it natively; the member to
    /// summon once it is gone, and seconds waited.
    revenant_resummon_after_foreign: Option<(usize, f32, f32)>,
    revenant_map_refresh_cleanup_pending: bool,
    revenant_cleanup_generation: u64,
    revenant_converted_souls: HashMap<u32, RevenantConvertedSoul>,
    revenant_debug_souls: Vec<RevenantDebugSoul>,
    revenant_pending_debug_soul: Option<RevenantPendingDebugSoul>,
    revenant_seen_deaths: HashSet<FieldInsHandle>,
    resurrection_accumulation: ResurrectionAccumulationSnapshot,
    teammate_resurrection_accumulations: Vec<TeammateResurrectionAccumulationSnapshot>,
}

#[derive(Clone, Copy, Default)]
struct RevenantSummonSnapshot {
    active: bool,
    hp_ratio: f32,
}

#[derive(Clone, Copy, Default)]
struct DuchessReplaySnapshot {
    hp: i32,
    status: [i32; 7],
    super_armor: f32,
}

#[derive(Clone)]
struct RevenantConvertedSoul {
    expires_at: Instant,
    buddy_param_id: u32,
    handle: Option<FieldInsHandle>,
}

#[derive(Clone, Copy)]
struct RevenantDebugSoul {
    expires_at: Instant,
    requested_at: Instant,
    handle: Option<FieldInsHandle>,
    creator_request_pending: bool,
    npc_id: i32,
    npc_param_id: i32,
    hide_at: Option<Instant>,
    character: usize,
    creator_previous: usize,
}

#[derive(Clone, Copy)]
struct RevenantPendingDebugSoul {
    candidate: RevenantPassiveCandidate,
    ready_at: Instant,
}

impl DuchessReplaySnapshot {
    fn payload_since(self, previous: Self) -> DuchessReplayPayload {
        let mut status = [0; 7];
        for (index, slot) in status.iter_mut().enumerate() {
            let current = self.status[index];
            let previous = previous.status[index];
            *slot = (current - previous).max(0);
        }

        DuchessReplayPayload {
            hp_damage: (previous.hp - self.hp).max(0),
            status,
            super_armor_damage: (previous.super_armor - self.super_armor).max(0.0),
        }
    }
}

impl ChargeState {
    fn new(now: Instant) -> Self {
        Self {
            role: None,
            skill_layers: [0.0, 0.0],
            ultimate: 0.0,
            saved_meters: None,
            role_outputs_cleared_at: None,
            last_update: now,
            last_skill_consume: now - Duration::from_secs_f32(SKILL_CONSUME_INTERVAL),
            last_recluse_absorb: now - Duration::from_secs_f32(RECLUSE_ABSORB_INTERVAL),
            last_hit_gain: now - Duration::from_secs_f32(ULTIMATE_HIT_GAIN_INTERVAL),
            last_kill_gain: now - Duration::from_secs_f32(ULTIMATE_KILL_GAIN_INTERVAL),
            last_critical_gain: now - Duration::from_secs_f32(ULTIMATE_CRITICAL_GAIN_INTERVAL),
            last_ultimate_discount: now - Duration::from_secs_f32(ULTIMATE_DISCOUNT_INTERVAL),
            last_damage_log: now,
            undertaker_buff_end: None,
            undertaker_buff_duration: UNDERTAKER_BUFF_SECONDS,
            undertaker_buff_start: now,
            undertaker_press_mark: 0,
            undertaker_trance_charge: 0.0,
            undertaker_tier2_applied: false,
            undertaker_auto_end_pending: false,
            undertaker_free_ultimate_end: None,
            undertaker_last_own_ultimate: None,
            executor_transform_end: None,
            executor_auto_end_pending: false,
            recluse_elements: [None, None, None],
            recluse_ready_magic: None,
            recluse_lock_element: None,
            recluse_lock_damage_module: None,
            recluse_lock_pos: None,
            recluse_lock_debug_points: [None; 5],
            ironeye_weakness_marks: HashMap::new(),
            ironeye_weakness_bursts: Vec::new(),
            ironeye_ult_poison: IroneyeUltPoison::default(),
            scholar_targets: HashMap::new(),
            scholar_observing: false,
            scholar_debug: ScholarScanDebug::default(),
            scholar_sympathy_hp: HashMap::new(),
            scholar_damage_numbers: Vec::new(),
            scholar_native_damage_ignores: HashMap::new(),
            scholar_enemy_effect_targets: Vec::new(),
            scholar_link_dotted: Vec::new(),
            relic_triggers: RelicTriggers::default(),
            executor_deflect: ExecutorDeflectPoise::default(),
            duchess_snapshots: HashMap::new(),
            duchess_pending: Vec::new(),
            recluse_blood_brands: HashMap::new(),
            recluse_blood_pending_damage: Vec::new(),
            recluse_blood_debug: RecluseBloodDebug::default(),
            recluse_blood_fixed_fp_accumulator: 0.0,
            recluse_outputs_clear_at: None,
            recluse_map_refresh_cleanup_pending: false,
            wylder_skill_lock_active: false,
            wylder_skill_lock_has_target: false,
            wylder_skill_lock_pos: None,
            wylder_skill_lock_scale: 1.0,
            wylder_hookshot_aim_target: None,
            wylder_hookshot_native: WylderHookshotNativeResolver::default(),
            wylder_hookshot_target: None,
            wylder_hookshot_movement_stop: WylderHookshotMovementStopDetector::default(),
            revenant_skill_move_hud: false,
            revenant_active_summon: None,
            revenant_effect_mask: 0,
            revenant_summon_hp: [1.0; REVENANT_SUMMON_COUNT],
            revenant_summon_handles: [None; REVENANT_SUMMON_COUNT],
            revenant_summon_effect_seen: [false; REVENANT_SUMMON_COUNT],
            revenant_summon_death_locked: [false; REVENANT_SUMMON_COUNT],
            revenant_summon_restore_timer: [0.0; REVENANT_SUMMON_COUNT],
            revenant_buddy_count: 0,
            revenant_known_buddy_handles: Vec::new(),
            revenant_bind_baseline: Vec::new(),
            revenant_pending_summon_bind: None,
            revenant_resummon_after_foreign: None,
            revenant_map_refresh_cleanup_pending: false,
            revenant_cleanup_generation: 0,
            revenant_converted_souls: HashMap::new(),
            revenant_debug_souls: Vec::new(),
            revenant_pending_debug_soul: None,
            revenant_seen_deaths: HashSet::new(),
            resurrection_accumulation: ResurrectionAccumulationSnapshot::default(),
            teammate_resurrection_accumulations: Vec::new(),
        }
    }

    fn sync(&mut self, now: Instant, hud_visible: bool) -> Option<HudSnapshot> {
        let delta = (now - self.last_update).as_secs_f32().clamp(0.0, 0.25);
        self.last_update = now;
        self.resurrection_accumulation = ResurrectionAccumulationSnapshot::default();
        self.teammate_resurrection_accumulations.clear();

        let world_chr_man = unsafe { WorldChrMan::instance_mut() }.ok()?;
        self.finish_revenant_map_refresh_cleanup(world_chr_man);
        self.finish_recluse_map_refresh_cleanup(world_chr_man);
        let (
            active_effects,
            locked_on_enemy,
            action_pressed,
            super_armor_progress,
            player_handle,
            player_team_type,
            player_position,
        ) = {
            let player = world_chr_man.main_player.as_mut()?;
            update_local_damage_module(player);
            // B92/B93: NR wall jump / climb markers for the HKS (nr_walljump.rs); runs with or without a role
            nr_walljump_frame(player, now);
            // B93h: NR physics jump rows for Nightfarers (nr_velocity.rs)
            nr_jump_velocity_frame(player);
            // B93: the game walk key held -> marker 884135 (nr_walkkey.rs; core-sprint tap = sprint toggle)
            nr_walkkey_frame(player, now);
            let active_effects = player
                .chr_ins
                .special_effect
                .entries()
                .map(|entry| entry.param_id)
                .collect::<Vec<_>>();
            let action_pressed = player.chr_ins.modules.action_request.action_requests.action();
            let super_armor = player.chr_ins.modules.as_ref().super_armor.as_ref();
            let super_armor_progress = normalized_super_armor(
                super_armor.sa_durability,
                super_armor.sa_durability_max,
            );
            (
                active_effects,
                player.locked_on_enemy,
                action_pressed,
                super_armor_progress,
                player.chr_ins.field_ins_handle,
                player.chr_ins.team_type,
                player.chr_ins.modules.as_ref().physics.as_ref().position,
            )
        };
        self.resurrection_accumulation = ResurrectionAccumulationSnapshot {
            active: active_effects.contains(&SP_RESURRECTION_ACCUMULATION_HUD),
            progress: super_armor_progress,
        };
        collect_resurrection_accumulation_teammate_snapshots(
            &mut self.teammate_resurrection_accumulations,
            world_chr_man,
            player_handle,
            player_team_type,
            player_position,
        );

        let role = active_role_from_effects(&active_effects);
        let damage_hook_events = drain_damage_hook_events();
        self.update_recluse_blood_song(world_chr_man, now, &damage_hook_events);
        // Nightreign-native hookshot (nr_fookshot.rs) replaces the SpEffect protocol 883120..883129.
        if !NATIVE_FOOKSHOT {
            self.update_wylder_hookshot_native_resolution(world_chr_man, &active_effects);
            self.update_wylder_hookshot_movement_stop(
                world_chr_man,
                &active_effects,
                role == Some(Role::Wylder),
                now,
            );
        }
        sync_precision_calibration_outputs(world_chr_man, &active_effects);
        set_revenant_summon_range_hook_active(role == Some(Role::Revenant));
        if role != self.role {
            if let Some(old_role) = self.role {
                let player = world_chr_man.main_player.as_mut()?;
                remove_role_outputs(player, role_config(old_role));
                if old_role == Role::Scholar {
                    self.clear_scholar_enemy_effects(world_chr_man, role_config(old_role));
                } else if old_role == Role::Ironeye {
                    self.clear_ironeye_weakness_marks(world_chr_man, role_config(old_role));
                } else if old_role == Role::Revenant {
                    self.clear_revenant_converted_souls(world_chr_man);
                }
            }
            if let Some(old_role) = self.role {
                self.saved_meters = Some((old_role, self.skill_layers, self.ultimate));
            }
            self.reset_for_role(role);
            self.role_outputs_cleared_at = None;
            if let Some(new_role) = role {
                self.start_role_meters(new_role);
            }
        }

        let Some(role) = role else {
            set_undertaker_auto_dodge_armed(false);
            ULTIMATE_DAMAGE_EVENTS.store(0, Ordering::Relaxed);
            self.scholar_sympathy_hp.clear();
            self.scholar_damage_numbers.clear();
            self.scholar_native_damage_ignores.clear();
            self.scholar_enemy_effect_targets.clear();
            self.duchess_snapshots.clear();
            duchess_phantom_clear(world_chr_man);
            self.ironeye_weakness_marks.clear();
            self.ironeye_weakness_bursts.clear();
            let player = world_chr_man.main_player.as_mut()?;
            // build.md B72: every frame this was 100+ engine removes of effects that are not there; on the change
            // to no role and then once a second is enough (nothing else applies role outputs without a role).
            if self.role_outputs_cleared_at.is_none_or(|t| (now - t).as_secs_f32() >= 1.0) {
                remove_all_role_outputs(player);
                remove_revenant_summon_death_effects_from_player(player);
                self.role_outputs_cleared_at = Some(now);
            }
            return None;
        };

        let config = role_config(role);
        if role == Role::Recluse {
            let current_damage_module =
                target_recluse_damage_module(world_chr_man, &locked_on_enemy);
            let current_element = current_damage_module.and_then(lookup_recluse_damage_element);
            if current_element.is_some() {
                self.recluse_lock_pos = locked_target_screen_pos(world_chr_man, &locked_on_enemy);
                self.recluse_lock_debug_points =
                    locked_target_debug_screen_points(world_chr_man, &locked_on_enemy);
                self.recluse_lock_damage_module = current_damage_module;
                self.recluse_lock_element = current_element;
            } else {
                self.recluse_lock_element = None;
                self.recluse_lock_damage_module = None;
                self.recluse_lock_pos = None;
                self.recluse_lock_debug_points = [None; 5];
            }
        } else {
            self.recluse_lock_element = None;
            self.recluse_lock_damage_module = None;
            self.recluse_lock_pos = None;
            self.recluse_lock_debug_points = [None; 5];
        }
        self.update_scholar_targets(world_chr_man, role, &active_effects, delta);
        self.update_wylder_skill_lock(world_chr_man, role, &active_effects);
        self.revenant_skill_move_hud =
            role == Role::Revenant && active_effects.contains(&SP_REVENANT_SKILL_MOVE_HUD);
        self.update_scholar_sympathy(world_chr_man, role, &active_effects, locked_on_enemy, now);
        self.update_ironeye_weakness(world_chr_man, role, now);
        self.ironeye_ult_poison.update(world_chr_man, role);
        self.update_duchess_replay_history(world_chr_man, role, now);
        self.executor_deflect.update(world_chr_man, role);
        // Transplantation B50: NR Restage phantom (duchess_phantom.rs).
        duchess_phantom_frame(world_chr_man, role == Role::Duchess, now);
        if role == Role::Revenant {
            patch_revenant_buddy_stones_once();
        }
        self.update_revenant_summons(world_chr_man, role, &active_effects, delta);
        self.update_revenant_passive(world_chr_man, role, now);
        if role == Role::Revenant {
            // B88: only the family's native summon HUD is hidden; an item spirit ash keeps its own
            let revenant_buddy_handles = revenant_split_foreign_buddies(world_chr_man).0;
            hide_revenant_native_summon_hud(&revenant_buddy_handles);
        }
        let world_chr_man_ptr = world_chr_man as *mut WorldChrMan;
        let player = world_chr_man.main_player.as_mut()?;
        update_local_damage_module(player);
        self.log_damage_diagnostics(now);
        self.advance_skill(config, now, delta);
        self.advance_ultimate(config, now, delta);
        let anim = crate::nightfarer_input::current_anim(player).0 % 1_000_000;
        crate::nightfarer_input::set_ultimate_hold_blocked(guardian_hold_step(
            config.role,
            anim,
            &mut self.ultimate,
            delta,
        ));
        if config.role == Role::Raider {
            raider_stele_unstick(player, anim, now);
            if crate::revenant_cleanup::log_enabled() {
                raider_stele_diag(player, anim, now);
            }
        }
        self.apply_debug_full_meters(config);
        self.apply_pending_undertaker_events(player, config);
        self.apply_pending_executor_events(player, config);
        self.clear_recluse_transient_outputs(player, config, now);
        self.consume_damage_events(now);
        self.consume_inputs(
            player,
            config,
            &active_effects,
            self.recluse_lock_element,
            self.recluse_lock_damage_module,
            world_chr_man_ptr,
            now,
        );
        self.sync_output_speffects(player, config);
        self.relic_triggers.update(player, config.role);
        // Transplantation B56: NR arms the trance auto-dodge on the enhanced-trance row 709010 (nightreign.exe 0x498c50),
        // whoever runs the clock (this DLL's 15 s buff, or the HKS core's own clock when the gauge was not full).
        set_undertaker_auto_dodge_armed(
            config.role == Role::Undertaker && chr_has_speffect(&player.chr_ins, SP_NR_ENHANCED_TRANCE),
        );
        if config.role == Role::Undertaker {
            let (buff, buff_left) = match self.undertaker_buff_end {
                Some(end) => (
                    if self.undertaker_buff_duration >= UNDERTAKER_ENHANCED_BUFF_SECONDS { 2 } else { 1 },
                    end.saturating_duration_since(now).as_secs_f32(),
                ),
                None => (0, 0.0),
            };
            if crate::revenant_cleanup::log_enabled() {
                log_undertaker_trance_state(player, buff, buff_left, self.skill_layers[0]);
            }
        } else {
            reset_undertaker_trance_log();
        }

        for hit in due_duchess_hits(&mut self.duchess_pending, now) {
            Self::apply_duchess_replay(world_chr_man, hit.target, hit.damage_module, hit.payload);
        }
        Some(self.snapshot(world_chr_man, config, action_pressed, now, hud_visible))
    }

    /// build.md B70 (user 2026-11-24: "after becoming a Nightfarer the skill and ultimate keys do nothing"; with the
    /// release meters both started at 0 on every role change, and a death/reload re-applies the role marker, so it
    /// emptied them again). The same role coming back keeps its meters; a newly chosen role starts with the skill ready
    /// (NR: available at the start of an expedition) and an empty ultimate gauge.
    fn start_role_meters(&mut self, role: Role) {
        match self.saved_meters {
            Some((saved_role, layers, ultimate)) if saved_role == role => {
                self.skill_layers = layers;
                self.ultimate = ultimate;
            }
            _ => {
                self.skill_layers = [1.0, 1.0];
                self.ultimate = 0.0;
            }
        }
    }

    /// nightfarer_debug.ini `full_meters=1`: skill and ultimate always ready (tests only; the Undertaker trance and the
    /// Executor transformation keep their own clocks).
    fn apply_debug_full_meters(&mut self, config: &RoleConfig) {
        if !*DEBUG_FULL_METERS {
            return;
        }
        if !(config.skill_kind == SkillKind::UndertakerBuff && self.undertaker_buff_end.is_some()) {
            self.skill_layers = [1.0, 1.0];
        }
        if self.executor_transform_end.is_none() {
            self.ultimate = 1.0;
        }
    }

    fn reset_for_role(&mut self, role: Option<Role>) {
        self.role = role;
        self.skill_layers = [0.0, 0.0];
        self.ultimate = 0.0;
        self.last_skill_consume =
            self.last_update - Duration::from_secs_f32(SKILL_CONSUME_INTERVAL);
        self.last_recluse_absorb =
            self.last_update - Duration::from_secs_f32(RECLUSE_ABSORB_INTERVAL);
        self.last_hit_gain = self.last_update - Duration::from_secs_f32(ULTIMATE_HIT_GAIN_INTERVAL);
        self.last_kill_gain =
            self.last_update - Duration::from_secs_f32(ULTIMATE_KILL_GAIN_INTERVAL);
        self.last_critical_gain =
            self.last_update - Duration::from_secs_f32(ULTIMATE_CRITICAL_GAIN_INTERVAL);
        self.last_ultimate_discount =
            self.last_update - Duration::from_secs_f32(ULTIMATE_DISCOUNT_INTERVAL);
        self.undertaker_buff_end = None;
        self.undertaker_buff_duration = UNDERTAKER_BUFF_SECONDS;
        self.undertaker_auto_end_pending = false;
        self.undertaker_free_ultimate_end = None;
        self.undertaker_last_own_ultimate = None;
        self.executor_transform_end = None;
        self.executor_auto_end_pending = false;
        self.recluse_elements = [None, None, None];
        self.recluse_ready_magic = None;
        self.recluse_lock_element = None;
        self.recluse_lock_damage_module = None;
        self.recluse_lock_pos = None;
        self.recluse_lock_debug_points = [None; 5];
        self.wylder_skill_lock_active = false;
        self.wylder_skill_lock_has_target = false;
        self.wylder_skill_lock_pos = None;
        self.wylder_skill_lock_scale = 1.0;
        self.wylder_hookshot_aim_target = None;
        self.wylder_hookshot_movement_stop.reset();
        self.revenant_skill_move_hud = false;
        self.scholar_targets.clear();
        self.scholar_observing = false;
        self.scholar_sympathy_hp.clear();
        self.scholar_damage_numbers.clear();
        self.scholar_native_damage_ignores.clear();
        self.scholar_enemy_effect_targets.clear();
        self.clear_duchess_replay();
        self.ironeye_weakness_marks.clear();
        self.ironeye_weakness_bursts.clear();
        self.recluse_outputs_clear_at = None;
        self.revenant_active_summon = None;
        self.revenant_effect_mask = 0;
        self.revenant_summon_hp = [1.0; REVENANT_SUMMON_COUNT];
        self.revenant_summon_handles = [None; REVENANT_SUMMON_COUNT];
        self.revenant_summon_effect_seen = [false; REVENANT_SUMMON_COUNT];
        self.revenant_summon_death_locked = [false; REVENANT_SUMMON_COUNT];
        self.revenant_summon_restore_timer = [0.0; REVENANT_SUMMON_COUNT];
        self.revenant_buddy_count = 0;
        self.revenant_known_buddy_handles.clear();
        self.revenant_bind_baseline.clear();
        self.revenant_pending_summon_bind = None;
        self.revenant_map_refresh_cleanup_pending = false;
        self.revenant_converted_souls.clear();
        self.revenant_debug_souls.clear();
        self.revenant_pending_debug_soul = None;
        self.revenant_seen_deaths.clear();
    }

    fn recluse_blood_debug(&self) -> RecluseBloodDebug {
        self.recluse_blood_debug
    }

    fn resurrection_accumulation_snapshot(&self) -> ResurrectionAccumulationSnapshot {
        self.resurrection_accumulation
    }

    fn teammate_resurrection_accumulation_snapshots(
        &self,
    ) -> &[TeammateResurrectionAccumulationSnapshot] {
        &self.teammate_resurrection_accumulations
    }

    fn begin_map_refresh(&mut self) {
        self.clear_duchess_replay();
        self.reset_revenant_presence_for_map_refresh();
        self.reset_recluse_for_map_refresh();
    }

    fn reset_recluse_for_map_refresh(&mut self) {
        // Keys are native damage-module addresses and cannot cross map epochs.
        if let Ok(mut elements) = RECLUSE_DAMAGE_ELEMENTS.lock() {
            elements.clear();
        }
        self.recluse_elements = [None; 3];
        self.recluse_ready_magic = None;
        self.recluse_lock_element = None;
        self.recluse_lock_damage_module = None;
        self.recluse_lock_pos = None;
        self.recluse_lock_debug_points = [None; 5];
        self.recluse_outputs_clear_at = None;
        self.recluse_map_refresh_cleanup_pending = true;
    }

    fn finish_recluse_map_refresh_cleanup(&mut self, world: &mut WorldChrMan) {
        if !self.recluse_map_refresh_cleanup_pending { return; }
        let Some(player) = world.main_player.as_mut() else { return; };
        // Clear before collecting this player's active effects or consuming inputs.
        clear_recluse_outputs(player, role_config(Role::Recluse));
        self.recluse_map_refresh_cleanup_pending = false;
    }

    fn observe_revenant_cleanup_generation(&mut self) {
        let generation = revenant_cleanup::generation();
        if self.revenant_cleanup_generation != generation {
            self.revenant_cleanup_generation = generation;
            self.invalidate_revenant_passive_bindings();
            self.clear_duchess_replay();
            self.reset_recluse_for_map_refresh();
        }
    }

    fn invalidate_revenant_passive_bindings(&mut self) {
        // Old handles/pointers may now name unrelated units. Never release them.
        self.revenant_debug_souls.clear();
        self.revenant_pending_debug_soul = None;
        self.revenant_converted_souls.clear();
        self.revenant_seen_deaths.clear();
    }

    fn reset_revenant_presence_for_map_refresh(&mut self) {
        self.revenant_active_summon = None;
        self.revenant_effect_mask = 0;
        self.revenant_summon_handles = [None; REVENANT_SUMMON_COUNT];
        self.revenant_summon_effect_seen = [true; REVENANT_SUMMON_COUNT];
        self.revenant_summon_restore_timer = [0.0; REVENANT_SUMMON_COUNT];
        self.revenant_skill_move_hud = false;
        self.revenant_buddy_count = 0;
        self.revenant_known_buddy_handles.clear();
        self.revenant_bind_baseline.clear();
        self.revenant_pending_summon_bind = None;
        self.revenant_map_refresh_cleanup_pending = true;
    }

    fn finish_revenant_map_refresh_cleanup(&mut self, world_chr_man: &mut WorldChrMan) {
        if !self.revenant_map_refresh_cleanup_pending {
            return;
        }
        let Some(player) = world_chr_man.main_player.as_mut() else {
            return;
        };

        remove_revenant_summon_active_effects_from_player(player);
        self.revenant_map_refresh_cleanup_pending = false;
    }

    fn update_revenant_summons(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        role: Role,
        active_effects: &[i32],
        delta: f32,
    ) {
        if role != Role::Revenant {
            self.revenant_active_summon = None;
            self.revenant_effect_mask = 0;
            self.revenant_summon_handles = [None; REVENANT_SUMMON_COUNT];
            self.revenant_summon_effect_seen = [false; REVENANT_SUMMON_COUNT];
            self.revenant_summon_death_locked = [false; REVENANT_SUMMON_COUNT];
            self.revenant_summon_restore_timer = [0.0; REVENANT_SUMMON_COUNT];
            self.revenant_skill_move_hud = false;
            self.revenant_buddy_count = 0;
            self.revenant_known_buddy_handles.clear();
            self.revenant_bind_baseline.clear();
            self.revenant_pending_summon_bind = None;
            remove_revenant_summon_death_effects(world_chr_man);
            remove_revenant_summon_active_effects(world_chr_man);
            return;
        }

        // B88: summons that are not the family (spirit ashes used as items) are never bound to a family slot; their
        // handles are remembered while they are alive because the chr outlives its group while it disappears.
        let (current_buddy_handles, foreign_present) = revenant_split_foreign_buddies(world_chr_man);
        if crate::revenant_cleanup::log_enabled() {
            revenant_buddy_diag(world_chr_man, active_effects, self.revenant_active_summon, self.revenant_pending_summon_bind);
        }
        let buddy_npc_ids = revenant_buddy_param_npc_ids();
        self.revenant_buddy_count = current_buddy_handles.len();
        self.revenant_effect_mask = 0;
        for (index, effect) in REVENANT_SUMMON_EFFECTS.into_iter().enumerate() {
            let active_now = active_effects.contains(&effect);
            if active_now {
                self.revenant_effect_mask |= 1 << index;
            }
            if active_now && !self.revenant_summon_effect_seen[index] && foreign_present {
                // natively this trigger only recalls the other summon; summon the member once it is gone
                self.revenant_resummon_after_foreign = Some((index, 0.0, 0.0));
                append_damage_log(&format!("[revenant] family {index} triggered while another summon is out: recall it, then summon"));
            } else if active_now && !self.revenant_summon_effect_seen[index] {
                self.revenant_active_summon = if let Some(previous) = self.revenant_active_summon {
                    if let Some(hp_ratio) = revenant_buddy_hp_ratio_by_slot(
                        world_chr_man,
                        previous,
                        self.revenant_summon_handles[previous],
                    ) {
                        self.revenant_summon_hp[previous] = hp_ratio;
                    }
                    self.revenant_summon_handles[previous] = None;
                    self.revenant_summon_restore_timer[previous] = 0.0;
                    self.revenant_pending_summon_bind = None;
                    self.revenant_bind_baseline.clear();
                    None
                } else {
                    self.revenant_summon_handles[index] = None;
                    self.revenant_summon_restore_timer[index] =
                        REVENANT_SUMMON_HP_RESTORE_SECONDS;
                    self.revenant_bind_baseline = self.revenant_known_buddy_handles.clone();
                    self.revenant_pending_summon_bind = Some(index);
                    Some(index)
                };
            }
            self.revenant_summon_effect_seen[index] = active_now;
        }

        if let Some((index, clear_for, total)) = self.revenant_resummon_after_foreign {
            let clear_for = if foreign_present { 0.0 } else { clear_for + delta };
            let total = total + delta;
            if clear_for >= REVENANT_RESUMMON_CLEAR_SECONDS {
                self.revenant_resummon_after_foreign = None;
                if let Some(player) = world_chr_man.main_player.as_mut() {
                    let effect = REVENANT_SUMMON_EFFECTS[index];
                    player.chr_ins.remove_speffect(effect);
                    player.apply_speffect(effect, true);
                    self.revenant_summon_effect_seen[index] = false;
                    append_damage_log(&format!("[revenant] other summon gone: summon family {index}"));
                }
            } else if total >= REVENANT_RESUMMON_GIVE_UP_SECONDS {
                self.revenant_resummon_after_foreign = None;
                append_damage_log(&format!("[revenant] other summon still out after {total:.1} s: family {index} not summoned"));
            } else {
                self.revenant_resummon_after_foreign = Some((index, clear_for, total));
            }
        }

        let mut active_index = self.revenant_active_summon;
        if let Some(index) = active_index {
            let should_restore_hp = self.revenant_pending_summon_bind == Some(index)
                || self.revenant_summon_handles[index].is_none()
                || self.revenant_summon_restore_timer[index] > 0.0;
            let restore_hp_ratio = self.revenant_summon_hp[index].clamp(0.0, 1.0);
            let mut hp_ratio = None;
            let mut removed_by_system = false;

            if let Some(group_chr) =
                revenant_buddy_group_by_param_id_mut(world_chr_man, REVENANT_BUDDY_PARAM_IDS[index])
            {
                if group_chr.disappear_requested && !should_restore_hp {
                    removed_by_system = true;
                } else {
                    if should_restore_hp {
                        apply_revenant_buddy_hp_ratio(group_chr.chr, restore_hp_ratio);
                    }
                    hp_ratio = if should_restore_hp {
                        Some(restore_hp_ratio)
                    } else {
                        revenant_buddy_hp_ratio(group_chr.chr)
                    };
                    if hp_ratio.is_some() {
                        self.revenant_summon_handles[index] = Some(group_chr.chr.field_ins_handle);
                        self.revenant_pending_summon_bind = None;
                        self.revenant_bind_baseline.clear();
                    }
                }
            }

            if !removed_by_system && hp_ratio.is_none() {
                hp_ratio = self.revenant_summon_handles[index].and_then(|handle| {
                    if should_restore_hp {
                        if let Some(chr) = revenant_buddy_chr_by_handle_mut(world_chr_man, handle) {
                            apply_revenant_buddy_hp_ratio(chr, restore_hp_ratio);
                        }
                        Some(restore_hp_ratio)
                    } else {
                        revenant_buddy_hp_ratio_by_handle(world_chr_man, handle)
                    }
                });
            }

            if !removed_by_system && hp_ratio.is_none() {
                let bind_was_pending = self.revenant_pending_summon_bind == Some(index);
                hp_ratio = (|| {
                    let handle = if bind_was_pending {
                        revenant_find_new_buddy_handle(
                            world_chr_man,
                            buddy_npc_ids[index],
                            &current_buddy_handles,
                            &self.revenant_bind_baseline,
                            &self.revenant_summon_handles,
                        )?
                    } else {
                        revenant_find_untracked_buddy_handle(
                            world_chr_man,
                            buddy_npc_ids[index],
                            &current_buddy_handles,
                            &self.revenant_summon_handles,
                        )?
                    };
                    if bind_was_pending {
                        if let Some(chr) = revenant_buddy_chr_by_handle_mut(world_chr_man, handle) {
                            apply_revenant_buddy_hp_ratio(chr, restore_hp_ratio);
                        }
                    }
                    self.revenant_summon_handles[index] = Some(handle);
                    self.revenant_pending_summon_bind = None;
                    self.revenant_bind_baseline.clear();
                    if bind_was_pending {
                        Some(restore_hp_ratio)
                    } else {
                        revenant_buddy_hp_ratio_by_handle(world_chr_man, handle)
                    }
                })();
            }

            if removed_by_system {
                self.revenant_summon_hp[index] = 0.0;
                self.revenant_summon_handles[index] = None;
                self.revenant_summon_restore_timer[index] = 0.0;
                self.revenant_pending_summon_bind = None;
                self.revenant_bind_baseline.clear();
                self.revenant_active_summon = None;
                active_index = None;
            } else if let Some(hp_ratio) = hp_ratio {
                self.revenant_summon_hp[index] = hp_ratio;
            } else if self.revenant_pending_summon_bind != Some(index)
                && self.revenant_summon_restore_timer[index] <= 0.0
            {
                self.revenant_summon_hp[index] = 0.0;
                self.revenant_summon_handles[index] = None;
                self.revenant_active_summon = None;
                active_index = None;
            } else {
                self.revenant_summon_handles[index] = None;
            }
        }

        for index in 0..REVENANT_SUMMON_COUNT {
            self.revenant_summon_restore_timer[index] =
                (self.revenant_summon_restore_timer[index] - delta).max(0.0);
            if active_index != Some(index) {
                self.revenant_summon_hp[index] = (self.revenant_summon_hp[index]
                    + REVENANT_FAMILY_REGEN_PER_SECOND[index] * delta)
                    .clamp(0.0, 1.0);
            }
        }
        self.sync_revenant_summon_death_effects(world_chr_man);
        let active_effect_index = self.revenant_active_summon.and_then(|index| {
            let hp_ratio = self.revenant_summon_handles[index]
                .and_then(|handle| revenant_buddy_chr_by_handle(world_chr_man, handle))
                .and_then(revenant_buddy_hp_ratio);
            revenant_active_effect_index(
                Some(index),
                self.revenant_pending_summon_bind,
                hp_ratio,
            )
        });
        sync_revenant_summon_active_effects(world_chr_man, active_effect_index);
        if self.revenant_pending_summon_bind.is_none() {
            self.revenant_known_buddy_handles = current_buddy_handles;
        }
    }

    fn sync_revenant_summon_death_effects(&mut self, world_chr_man: &mut WorldChrMan) {
        let Some(player) = world_chr_man.main_player.as_mut() else {
            return;
        };
        for index in 0..REVENANT_SUMMON_COUNT {
            let hp_ratio = self.revenant_summon_hp[index].clamp(0.0, 1.0);
            let effect = REVENANT_SUMMON_DEATH_EFFECTS[index];
            if hp_ratio <= 0.0 && !self.revenant_summon_death_locked[index] {
                player.apply_speffect(effect, true);
                self.revenant_summon_death_locked[index] = true;
            } else if hp_ratio >= REVENANT_SUMMON_REVIVE_READY_HP_RATIO
                && self.revenant_summon_death_locked[index]
            {
                player.chr_ins.remove_speffect(effect);
                self.revenant_summon_death_locked[index] = false;
            }
        }
    }

    fn update_revenant_passive(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        role: Role,
        now: Instant,
    ) {
        if role != Role::Revenant {
            return;
        }

        if !REVENANT_PASSIVE_BUDDY_ROUTE_ENABLED {
            for soul in self.revenant_converted_souls.values() {
                release_revenant_passive_soul(world_chr_man, soul);
            }
            self.revenant_converted_souls.clear();
            self.update_revenant_debug_souls(world_chr_man, now);
            // B69 (co-op): the passive soul is a debug-spawned character that exists only here; as a client its
            // attacks never reach the host's enemies, so no new soul is spawned there (the host keeps it).
            if !coop_is_client() {
                self.submit_pending_revenant_debug_soul(world_chr_man, now);
                self.try_queue_revenant_debug_kill(world_chr_man, now);
            }
            return;
        }

        self.update_revenant_converted_souls(world_chr_man, now);
        self.try_convert_revenant_kills(world_chr_man, now);
    }

    fn update_revenant_converted_souls(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        now: Instant,
    ) {
        for soul in self.revenant_converted_souls.values_mut() {
            if soul.handle.is_none() {
                if let Some(group_chr) =
                    revenant_buddy_group_by_param_id_mut(world_chr_man, soul.buddy_param_id)
                {
                    prepare_revenant_passive_buddy(group_chr.chr);
                    soul.handle = Some(group_chr.chr.field_ins_handle);
                }
            } else if let Some(handle) = soul.handle {
                if let Some(chr) = revenant_buddy_chr_by_handle_mut(world_chr_man, handle) {
                    prepare_revenant_passive_buddy(chr);
                }
            }
        }

        let mut expired = Vec::new();
        for (buddy_param_id, soul) in &self.revenant_converted_souls {
            let should_remove = now >= soul.expires_at
                || soul.handle.map_or(false, |handle| {
                    revenant_buddy_chr_by_handle(world_chr_man, handle)
                        .map_or(true, revenant_converted_soul_should_disappear)
                });
            if should_remove {
                expired.push(*buddy_param_id);
            }
        }

        for buddy_param_id in expired {
            if let Some(soul) = self.revenant_converted_souls.remove(&buddy_param_id) {
                release_revenant_passive_soul(world_chr_man, &soul);
            }
        }
    }

    fn try_convert_revenant_kills(&mut self, world_chr_man: &mut WorldChrMan, now: Instant) {
        let Some(player_handle) = world_chr_man
            .main_player
            .as_ref()
            .map(|player| player.chr_ins.field_ins_handle)
        else {
            return;
        };

        let mut candidates = Vec::new();
        for entry in world_chr_man.chr_inses_by_distance().iter() {
            let chr = unsafe { entry.chr_ins.as_ref() };
            let handle = chr.field_ins_handle;
            if self.revenant_seen_deaths.contains(&handle) {
                continue;
            }
            if let Some(candidate) = revenant_passive_candidate(chr, player_handle) {
                candidates.push(candidate);
            }
        }

        for candidate in candidates {
            self.revenant_seen_deaths.insert(candidate.handle);
            if self.revenant_converted_souls.len() >= REVENANT_CONVERTED_SOUL_LIMIT {
                continue;
            }
            if !revenant_passive_roll(candidate.handle, now) {
                continue;
            }

            let Some((buddy_param_id, trigger_effect)) = reserve_revenant_passive_buddy_slot(
                candidate.npc_param_id,
                candidate.npc_think_param_id,
                &self.revenant_converted_souls,
            ) else {
                continue;
            };

            request_revenant_passive_summon(world_chr_man, trigger_effect);
            self.revenant_converted_souls.insert(
                buddy_param_id,
                RevenantConvertedSoul {
                    expires_at: now + Duration::from_secs_f32(REVENANT_CONVERTED_SOUL_SECONDS),
                    buddy_param_id,
                    handle: None,
                },
            );
        }
    }

    fn clear_revenant_converted_souls(&mut self, world_chr_man: &mut WorldChrMan) {
        for soul in self.revenant_converted_souls.values() {
            release_revenant_passive_soul(world_chr_man, soul);
        }
        self.revenant_converted_souls.clear();
        for soul in self.revenant_debug_souls.drain(..) {
            release_revenant_debug_soul(world_chr_man, &soul);
        }
        self.revenant_pending_debug_soul = None;
        self.revenant_seen_deaths.clear();
    }

    fn update_revenant_debug_souls(&mut self, world_chr_man: &mut WorldChrMan, now: Instant) {
        for soul in &mut self.revenant_debug_souls {
            if soul.hide_at.is_some() {
                continue;
            }
            if soul.handle.is_none() {
                if revenant_creator_request_consumed(
                    soul.creator_request_pending,
                    world_chr_man.debug_chr_creator().spawn,
                ) {
                    soul.creator_request_pending = false;
                } else if soul.creator_request_pending {
                    continue;
                } else if world_chr_man.debug_chr_creator().spawn {
                    continue;
                }

                if let Some(mut chr_ptr) = world_chr_man.debug_chr_creator().last_created_chr {
                    let chr = unsafe { chr_ptr.as_mut() };
                    if revenant_created_soul_matches(soul, chr) {
                        prepare_revenant_debug_soul(chr);
                        request_revenant_debug_soul_animation(
                            chr,
                            REVENANT_CONVERTED_SOUL_APPEAR_ANIM_ID,
                        );
                        soul.handle = Some(chr.field_ins_handle);
                        soul.character = chr as *mut ChrIns as usize;
                    }
                }
            } else if let Some(handle) = soul.handle {
                if let Some(chr) = revenant_debug_chr_by_handle_mut(world_chr_man, handle) {
                    // Initial binding may revive the new instance; maintenance must
                    // not resurrect a dead soul before the removal pass below.
                    if soul.character == chr as *mut ChrIns as usize
                        && !revenant_converted_soul_should_disappear(chr) {
                        prepare_revenant_debug_soul(chr);
                    }
                }
            }
        }

        let mut index = 0;
        while index < self.revenant_debug_souls.len() {
            let soul = self.revenant_debug_souls[index];
            if let Some(hide_at) = soul.hide_at {
                let died_while_hiding = soul.handle.map_or(false, |handle| {
                    revenant_debug_chr_by_handle(world_chr_man, handle)
                        .map_or(true, |chr| soul.character != chr as *const ChrIns as usize
                            || revenant_converted_soul_should_disappear(chr))
                });
                if died_while_hiding || now >= hide_at {
                    let soul = self.revenant_debug_souls.swap_remove(index);
                    release_revenant_debug_soul(world_chr_man, &soul);
                } else {
                    index += 1;
                }
                continue;
            }

            let timed_out_unbound =
                soul.handle.is_none() && now.duration_since(soul.requested_at).as_secs_f32() > 2.0;
            let expired_by_time = now >= soul.expires_at || timed_out_unbound;
            let died_or_missing = soul.handle.map_or(false, |handle| {
                    revenant_debug_chr_by_handle(world_chr_man, handle)
                        .map_or(true, |chr| soul.character != chr as *const ChrIns as usize
                            || revenant_converted_soul_should_disappear(chr))
                });
            if died_or_missing {
                let soul = self.revenant_debug_souls.swap_remove(index);
                release_revenant_debug_soul(world_chr_man, &soul);
            } else if expired_by_time {
                if let Some(handle) = soul.handle {
                    if let Some(chr) = revenant_debug_chr_by_handle_mut(world_chr_man, handle) {
                        request_revenant_debug_soul_animation(
                            chr,
                            REVENANT_CONVERTED_SOUL_DISAPPEAR_ANIM_ID,
                        );
                    }
                    self.revenant_debug_souls[index].hide_at = Some(
                        now + Duration::from_secs_f32(REVENANT_CONVERTED_SOUL_END_ANIM_SECONDS),
                    );
                    index += 1;
                } else {
                    let soul = self.revenant_debug_souls.swap_remove(index);
                    release_revenant_debug_soul(world_chr_man, &soul);
                }
            } else {
                index += 1;
            }
        }
    }

    fn submit_pending_revenant_debug_soul(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        now: Instant,
    ) {
        let Some(pending) = self.revenant_pending_debug_soul else {
            return;
        };
        if revenant_cleanup::pending() {
            return;
        }
        let has_unbound_request = self
            .revenant_debug_souls
            .iter()
            .any(|soul| soul.handle.is_none());
        if !revenant_debug_spawn_submission_ready(
            world_chr_man.debug_chr_creator().spawn,
            has_unbound_request,
            now,
            pending.ready_at,
        ) {
            return;
        }

        if revenant_passive_candidate_validation(&pending.candidate).is_err() {
            self.revenant_pending_debug_soul = None;
            return;
        }

        let candidate = pending.candidate;
        let creator_previous = world_chr_man.debug_chr_creator().last_created_chr
            .map_or(0, |chr| chr.as_ptr() as usize);
        world_chr_man.spawn_debug_character(&ChrDebugSpawnRequest {
            chr_id: candidate.npc_id,
            chara_init_param_id: 0,
            npc_param_id: candidate.npc_param_id,
            npc_think_param_id: candidate.npc_think_param_id,
            event_entity_id: 0,
            talk_id: 0,
            is_player: false,
            pos_x: candidate.position.0,
            pos_y: candidate.position.1,
            pos_z: candidate.position.2,
        });
        self.revenant_debug_souls.push(RevenantDebugSoul {
            expires_at: now + Duration::from_secs_f32(REVENANT_CONVERTED_SOUL_SECONDS),
            requested_at: now,
            handle: None,
            creator_request_pending: true,
            npc_id: candidate.npc_id,
            npc_param_id: candidate.npc_param_id,
            hide_at: None,
            character: 0,
            creator_previous,
        });
        self.revenant_pending_debug_soul = None;
    }

    fn try_queue_revenant_debug_kill(&mut self, world_chr_man: &mut WorldChrMan, now: Instant) {
        let Some(player_handle) = world_chr_man
            .main_player
            .as_ref()
            .map(|player| player.chr_ins.field_ins_handle)
        else {
            return;
        };

        if self.revenant_pending_debug_soul.is_some()
            || self.revenant_debug_souls.len() >= REVENANT_CONVERTED_SOUL_LIMIT
        {
            return;
        }

        let mut candidates = Vec::new();
        for entry in world_chr_man.chr_inses_by_distance().iter() {
            let chr = unsafe { entry.chr_ins.as_ref() };
            let handle = chr.field_ins_handle;
            if self.revenant_seen_deaths.contains(&handle) {
                continue;
            }
            if let Some(candidate) = revenant_passive_candidate(chr, player_handle) {
                candidates.push(candidate);
            }
        }

        for candidate in candidates {
            self.revenant_seen_deaths.insert(candidate.handle);
            if self.revenant_debug_souls.len() >= REVENANT_CONVERTED_SOUL_LIMIT {
                break;
            }
            if !revenant_passive_roll(candidate.handle, now) {
                continue;
            }

            self.revenant_pending_debug_soul = Some(RevenantPendingDebugSoul {
                candidate,
                ready_at: now + REVENANT_DEBUG_SPAWN_DELAY,
            });
            break;
        }
    }

    fn begin_undertaker_skill(&mut self, enhanced: bool, now: Instant) -> i32 {
        let (duration, effect) = if enhanced {
            (UNDERTAKER_ENHANCED_BUFF_SECONDS, SP_UNDERTAKER_ENHANCED_SKILL_BUFF)
        } else {
            (UNDERTAKER_BUFF_SECONDS, SP_UNDERTAKER_NORMAL_SKILL_BUFF)
        };
        self.undertaker_buff_duration = duration;
        self.undertaker_buff_end = Some(now + Duration::from_secs_f32(duration));
        self.undertaker_buff_start = now;
        self.undertaker_press_mark = crate::nightfarer_input::skill_press_edges();
        self.undertaker_trance_charge = 0.0;
        self.undertaker_tier2_applied = false;
        self.skill_layers = [1.0, 0.0];
        if enhanced {
            // build.md B80: NR skill text 412109 "consume the whole ultimate gauge" and the controls hint 144895
            // (gauge full; or press heavy attack while holding the skill): the enhanced trance spends the gauge.
            self.ultimate = 0.0;
        }
        effect
    }

    fn advance_skill(&mut self, config: &RoleConfig, now: Instant, delta: f32) {
        match config.skill_kind {
            SkillKind::NoCooldown => {
                self.skill_layers = [1.0, 0.0];
            }
            SkillKind::Timed => {
                advance_layered_charge(
                    &mut self.skill_layers,
                    config.skill_charges,
                    delta / config.skill_cooldown,
                );
            }
            SkillKind::UndertakerBuff => {
                if let Some(end) = self.undertaker_buff_end {
                    let remaining = (end - now).as_secs_f32();
                    if remaining <= 0.0 {
                        self.undertaker_buff_end = None;
                        self.skill_layers = [0.0, 0.0];
                        self.undertaker_auto_end_pending = true;
                    } else {
                        self.skill_layers = [
                            (remaining / self.undertaker_buff_duration).clamp(0.0, 1.0),
                            0.0,
                        ];
                    }
                } else {
                    advance_layered_charge(
                        &mut self.skill_layers,
                        1,
                        delta / config.skill_cooldown,
                    );
                }
            }
        }
    }

    fn advance_ultimate(&mut self, config: &RoleConfig, now: Instant, delta: f32) {
        if config.role == Role::Undertaker {
            if self
                .undertaker_free_ultimate_end
                .is_some_and(|end| (end - now).as_secs_f32() <= 0.0)
            {
                self.undertaker_free_ultimate_end = None;
            }
        }

        if config.role == Role::Executor {
            if let Some(end) = self.executor_transform_end {
                let remaining = (end - now).as_secs_f32();
                if remaining <= 0.0 {
                    self.executor_transform_end = None;
                    self.ultimate = 0.0;
                    self.executor_auto_end_pending = true;
                } else {
                    self.ultimate = (remaining / EXECUTOR_TRANSFORM_SECONDS).clamp(0.0, 1.0);
                }
                return;
            }
        }

        self.ultimate = (self.ultimate + delta / config.ultimate_cooldown).clamp(0.0, 1.0);
    }

    /// Adds a hit / kill / critical ultimate gain; during a trance the full amount also feeds the tier count
    /// (NR 0x498d40 adds what the hit would give, regardless of a full gauge).
    fn gain_ultimate(&mut self, amount: f32) {
        self.ultimate = (self.ultimate + amount).clamp(0.0, 1.0);
        if self.undertaker_buff_end.is_some() {
            self.undertaker_trance_charge += amount;
        }
    }

    fn apply_pending_undertaker_events(
        &mut self,
        player: &mut eldenring::cs::PlayerIns,
        config: &RoleConfig,
    ) {
        // build.md B67: NR trance tier 2 (0x499330): once the trance's hits have given 45 of the 999.99 gauge
        // (HeroParam.ultimateArtCharge), add 709051 (attack x1.1, VFX 503910) next to tier 1 709050. The core clears
        // both with 709055 when the trance ends.
        if config.role == Role::Undertaker
            && undertaker_tier2_due(
                self.undertaker_buff_end.is_some(),
                self.undertaker_tier2_applied,
                self.undertaker_trance_charge,
            )
        {
            player.apply_speffect(SP_UNDERTAKER_TRANCE_TIER2, true);
            self.undertaker_tier2_applied = true;
            log_line(format!(
                "[nightfarer] undertaker trance tier 2 (709051) after {:.3} of the gauge from hits",
                self.undertaker_trance_charge
            ));
        }
        if config.role == Role::Undertaker && self.undertaker_auto_end_pending {
            log_line("[nightfarer] undertaker trance buff auto end (880915)");
            clear_undertaker_skill_effects(player);
            player.apply_speffect(config.effect(SP_UNDERTAKER_SKILL_AUTO_END), true);
            self.undertaker_auto_end_pending = false;
        }
    }

    fn apply_pending_executor_events(
        &mut self,
        player: &mut eldenring::cs::PlayerIns,
        config: &RoleConfig,
    ) {
        if config.role == Role::Executor && self.executor_auto_end_pending {
            player.apply_speffect(config.effect(SP_EXECUTOR_ULTIMATE_AUTO_END), true);
            self.executor_auto_end_pending = false;
        }
    }

    fn log_damage_diagnostics(&mut self, now: Instant) {
        if (now - self.last_damage_log).as_secs_f32() < DAMAGE_LOG_INTERVAL {
            return;
        }
        self.last_damage_log = now;

        let calls = DAMAGE_HOOK_CALLS.swap(0, Ordering::Relaxed);
        let positive = DAMAGE_HOOK_POSITIVE.swap(0, Ordering::Relaxed);
        let excluded = DAMAGE_HOOK_EXCLUDED_LOCAL.swap(0, Ordering::Relaxed);
        if calls == 0 && positive == 0 && excluded == 0 {
            return;
        }

        append_damage_log(&format!(
            "[damage] calls={calls} positive={positive} excluded_local={excluded} local=0x{:X} last_target=0x{:X} last_r8=0x{:X} last_offset=0x{:X} last_value={}",
            LOCAL_DAMAGE_MODULE.load(Ordering::Relaxed),
            DAMAGE_HOOK_LAST_TARGET.load(Ordering::Relaxed),
            DAMAGE_HOOK_LAST_DATA.load(Ordering::Relaxed),
            DAMAGE_HOOK_LAST_OFFSET.load(Ordering::Relaxed),
            DAMAGE_HOOK_LAST_VALUE.load(Ordering::Relaxed),
        ));
    }

    fn consume_damage_events(&mut self, now: Instant) {
        let hits = ULTIMATE_DAMAGE_EVENTS.swap(0, Ordering::Relaxed);
        if self.executor_transform_end.is_some() {
            return;
        }
        if hits > 0 && self.hit_gain_ready(now) {
            self.gain_ultimate(ULTIMATE_HIT_GAIN);
            self.last_hit_gain = now;
        }
    }

    fn update_scholar_targets(
        &mut self,
        world_chr_man: &WorldChrMan,
        role: Role,
        active_effects: &[i32],
        delta: f32,
    ) {
        self.scholar_observing = role == Role::Scholar
            && active_effects.contains(&role_config(Role::Scholar).effect(SP_SCHOLAR_OBSERVE));
        for target in self.scholar_targets.values_mut() {
            target.visible = false;
        }
        self.scholar_debug = ScholarScanDebug::default();

        if self.scholar_observing {
            let Some(player) = world_chr_man.main_player.as_ref() else {
                self.decay_scholar_targets(world_chr_man, delta);
                return;
            };
            let player_pos = player.chr_ins.modules.as_ref().physics.as_ref().position;

            let mut debug_candidate_score = f32::MAX;
            let mut scanned = 0usize;
            for entry in world_chr_man.chr_inses_by_distance().iter() {
                if scanned >= SCHOLAR_SCAN_MAX_DISTANCE_ENTRIES {
                    break;
                }
                scanned += 1;
                self.scholar_debug.scanned += 1;

                let chr = unsafe { entry.chr_ins.as_ref() };
                if let Some(reason) = scholar_reject_reason(chr) {
                    match reason {
                        ScholarRejectReason::Type => self.scholar_debug.type_skip += 1,
                        ScholarRejectReason::Hidden => self.scholar_debug.hidden_skip += 1,
                        ScholarRejectReason::Hp => self.scholar_debug.hp_skip += 1,
                    }
                    continue;
                }
                let Some(screen_pos) = scholar_target_screen_pos(chr) else {
                    self.scholar_debug.screen_skip += 1;
                    continue;
                };
                if !scholar_screen_pos_in_lens(screen_pos) {
                    self.scholar_debug.screen_skip += 1;
                    continue;
                }

                let target_pos = scholar_chr_physics_position(chr);
                let target_distance = distance_havok(player_pos, target_pos);
                if !scholar_in_lock_target_volume(player.as_ref(), target_pos, target_distance) {
                    self.scholar_debug.range_skip += 1;
                    continue;
                }
                let scan_gain = scholar_scan_gain(target_distance);
                if scan_gain <= 0.0 {
                    self.scholar_debug.range_skip += 1;
                    continue;
                }
                if let Some(score) = scholar_screen_pos_lens_score(screen_pos) {
                    if score < debug_candidate_score {
                        debug_candidate_score = score;
                        self.scholar_debug.candidate =
                            scholar_candidate_debug(chr, target_distance, player.as_ref());
                    }
                }
                if !scholar_has_line_of_sight(chr, player.as_ref()) {
                    self.scholar_debug.los_skip += 1;
                    continue;
                }
                let gain = scan_gain * delta;
                let target = self
                    .scholar_targets
                    .entry(chr.field_ins_handle)
                    .or_default();
                target.progress = (target.progress + gain).clamp(0.0, 1.0);
                target.pos = screen_pos;
                target.visible = true;
                target.handle = Some(chr.field_ins_handle);
                self.scholar_debug.accepted += 1;
            }
        }

        self.decay_scholar_targets(world_chr_man, delta);
    }

    fn decay_scholar_targets(&mut self, world_chr_man: &WorldChrMan, delta: f32) {
        let mut expired = Vec::new();
        for (handle, target) in self.scholar_targets.iter_mut() {
            if !target.visible {
                let Some(chr) = world_chr_man.chr_ins_by_handle(handle) else {
                    expired.push(*handle);
                    continue;
                };
                if scholar_reject_reason(chr).is_some() {
                    expired.push(*handle);
                    continue;
                }
                let Some(screen_pos) = scholar_target_screen_pos(chr) else {
                    expired.push(*handle);
                    continue;
                };
                if !scholar_screen_pos_on_view(screen_pos) {
                    expired.push(*handle);
                    continue;
                }
                target.pos = screen_pos;
                // build.md B80: NR relic 7036200 (always on) halves the decline of the progress.
                target.progress = (target.progress - SCHOLAR_SCAN_DECAY * 0.5 * delta).clamp(0.0, 1.0);
            }
        }
        for handle in expired {
            self.scholar_targets.remove(&handle);
        }
        self.scholar_targets
            .retain(|_, target| target.progress > 0.001 || target.visible);
    }

    fn update_wylder_skill_lock(
        &mut self,
        world_chr_man: &WorldChrMan,
        role: Role,
        active_effects: &[i32],
    ) {
        self.wylder_skill_lock_active = role == Role::Wylder
            && active_effects.contains(&role_config(Role::Wylder).effect(SP_WYLDER_SKILL_LOCK));
        let target = self
            .wylder_skill_lock_active
            .then(|| wylder_skill_lock_target(world_chr_man))
            .flatten();
        self.wylder_skill_lock_pos = target.map(|target| target.screen_pos);
        self.wylder_skill_lock_scale = target
            .map(|target| wylder_skill_lock_distance_scale(target.distance))
            .unwrap_or(1.0);
        self.wylder_skill_lock_has_target = self.wylder_skill_lock_pos.is_some();
        if self.wylder_skill_lock_active {
            self.wylder_hookshot_aim_target = target;
        }
        // claw bullets spawned by the TAE are pointed at this enemy (nightfarer_slots.rs)
        publish_hookshot_aim(self.wylder_hookshot_aim_target.and_then(|target| match target.kind {
            WylderSkillLockTargetKind::Enemy(handle) => Some(handle),
            _ => None,
        }));
        publish_fookshot_aim(self.wylder_hookshot_aim_target.and_then(|target| match target.kind {
            WylderSkillLockTargetKind::Enemy(handle) => Some(FookShotTarget::Chr(handle)),
            WylderSkillLockTargetKind::Map => Some(FookShotTarget::Point([target.world_pos.0, target.world_pos.1, target.world_pos.2])),
        }));
    }

    fn update_wylder_hookshot_native_resolution(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        active_effects: &[i32],
    ) {
        let active = active_effects.contains(&SP_WYLDER_HOOKSHOT_RESOLVE_ACTIVE);
        let started = active && !self.wylder_hookshot_native.active;
        if started {
            self.wylder_hookshot_target = None;
            clear_wylder_hookshot_player_outputs(world_chr_man);
            hookshot_watch_begin(self.wylder_hookshot_aim_target.and_then(|target| match target.kind {
                WylderSkillLockTargetKind::Enemy(handle) => Some(handle),
                _ => None,
            }));
        }
        if !active {
            hookshot_watch_end(self.wylder_hookshot_native.is_resolved());
            self.wylder_hookshot_native.update(false, None);
            clear_wylder_hookshot_player_outputs(world_chr_man);
            return;
        }
        if self.wylder_hookshot_native.is_resolved() {
            return;
        }

        let enemy = active
            .then(|| wylder_hookshot_target_result(world_chr_man))
            .flatten()
            .or_else(|| hookshot_watch_fallback(world_chr_man));
        let aimed_map = self
            .wylder_hookshot_aim_target
            .is_some_and(|target| target.kind == WylderSkillLockTargetKind::Map);
        let result = enemy
            .map(|(_, result)| result)
            .or_else(|| aimed_map.then_some(WylderHookshotNativeResult::PullToMap));
        let emitted = self.wylder_hookshot_native.update(active, result);

        if let Some((handle, _)) = enemy {
            self.wylder_hookshot_target = Some(handle);
            if let Some(target) = world_chr_man.chr_ins_by_handle_mut(&handle) {
                target.remove_speffect(SP_WYLDER_HOOKSHOT_IMPACT_ACCEPTED);
                target.remove_speffect(SP_WYLDER_HOOKSHOT_IMPACT_REJECTED);
            }
        }

        let Some(result) = emitted else {
            return;
        };
        clear_wylder_hookshot_player_outputs(world_chr_man);
        let Some(player) = world_chr_man.main_player.as_mut() else {
            return;
        };
        log_line(format!("[nightfarer] hookshot result {result:?} target {:?}", self.wylder_hookshot_target));
        if result == WylderHookshotNativeResult::PullEnemy {
            if let Some(handle) = self.wylder_hookshot_target {
                begin_hookshot_pull(handle);
            }
        }
        let output = match result {
            WylderHookshotNativeResult::PullEnemy => SP_WYLDER_HOOKSHOT_PULL_ENEMY,
            WylderHookshotNativeResult::PullToEnemy => SP_WYLDER_HOOKSHOT_PULL_TO_ENEMY,
            WylderHookshotNativeResult::PullToMap => SP_WYLDER_HOOKSHOT_PULL_TO_MAP,
        };
        player.apply_speffect(output, true);
    }

    fn update_wylder_hookshot_movement_stop(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        active_effects: &[i32],
        wylder_active: bool,
        now: Instant,
    ) {
        let active = wylder_active
            && active_effects.contains(&SP_WYLDER_HOOKSHOT_MOVEMENT_ACTIVE);
        if !active {
            set_hookshot_steer(None);
            let was_active = self.wylder_hookshot_movement_stop.active;
            self.wylder_hookshot_movement_stop.reset();
            if let Some(player) = world_chr_man.main_player.as_mut() {
                player
                    .chr_ins
                    .remove_speffect(SP_WYLDER_HOOKSHOT_MOVEMENT_STOP);
            }
            if was_active {
                self.wylder_hookshot_target = None;
                self.wylder_hookshot_aim_target = None;
            }
            return;
        }

        let Some((player_position, player_capsule)) = world_chr_man
            .main_player
            .as_ref()
            .map(|player| {
                (
                    scholar_chr_physics_position(&player.chr_ins),
                    wylder_hookshot_chr_capsule(&player.chr_ins),
                )
            })
        else {
            set_hookshot_steer(None);
            self.wylder_hookshot_movement_stop.reset();
            return;
        };
        let candidate = self.wylder_hookshot_movement_destination(active_effects);
        if !self.wylder_hookshot_movement_stop.active {
            self.wylder_hookshot_movement_stop
                .begin(candidate, player_position, now);
            if let Some(player) = world_chr_man.main_player.as_mut() {
                player
                    .chr_ins
                    .remove_speffect(SP_WYLDER_HOOKSHOT_MOVEMENT_STOP);
            }
        } else {
            self.wylder_hookshot_movement_stop.set_destination_if_missing(
                candidate,
                player_position,
                now,
            );
        }

        let target = self
            .wylder_hookshot_movement_stop
            .destination
            .and_then(|destination| {
                wylder_hookshot_destination_sample(world_chr_man, destination)
            });
        let target_position = target.map(|(position, _)| position);
        let target_capsule = target.and_then(|(_, capsule)| capsule);
        let player_physics = world_chr_man
            .main_player
            .as_ref()
            .map(|player| player.chr_ins.modules.as_ref().physics.as_ref() as *const _ as usize);
        // steer at the lock-on point for enemies (the stop detector keeps the physics position)
        let steer_position = match self.wylder_hookshot_movement_stop.destination {
            Some(WylderHookshotMovementDestination::Enemy(handle)) => world_chr_man
                .chr_ins_by_handle(&handle)
                .map(hookshot_lock_point)
                .or(target_position),
            _ => target_position,
        };
        set_hookshot_steer(match (player_physics, steer_position) {
            (Some(physics), Some(position)) => Some(hookshot_steer_for(physics, position, target_capsule.is_some(), false)),
            _ => None,
        });
        if !self
            .wylder_hookshot_movement_stop
            .sample(
                player_position,
                target_position,
                player_capsule,
                target_capsule,
                now,
            )
        {
            return;
        }
        if let Some(player) = world_chr_man.main_player.as_mut() {
            player.apply_speffect(SP_WYLDER_HOOKSHOT_MOVEMENT_STOP, true);
        }
    }

    fn wylder_hookshot_movement_destination(
        &self,
        active_effects: &[i32],
    ) -> Option<WylderHookshotMovementDestination> {
        let aimed_enemy = self.wylder_hookshot_aim_target.and_then(|target| {
            if let WylderSkillLockTargetKind::Enemy(handle) = target.kind {
                Some(WylderHookshotMovementDestination::Enemy(handle))
            } else {
                None
            }
        });
        let aimed_map = self.wylder_hookshot_aim_target.and_then(|target| {
            (target.kind == WylderSkillLockTargetKind::Map)
                .then_some(WylderHookshotMovementDestination::Point(target.world_pos))
        });
        let resolved_enemy = self
            .wylder_hookshot_target
            .map(WylderHookshotMovementDestination::Enemy);

        if active_effects.contains(&SP_WYLDER_HOOKSHOT_PULL_TO_ENEMY) {
            return resolved_enemy.or(aimed_enemy);
        }
        if active_effects.contains(&SP_WYLDER_HOOKSHOT_PULL_TO_MAP) {
            return aimed_map;
        }
        resolved_enemy.or(aimed_enemy)
    }

    fn update_ironeye_weakness(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        role: Role,
        now: Instant,
    ) {
        let config = role_config(Role::Ironeye);
        if role != Role::Ironeye {
            self.clear_ironeye_weakness_marks(world_chr_man, config);
            self.ironeye_weakness_bursts.clear();
            return;
        }

        self.ironeye_weakness_bursts
            .retain(|burst| (now - burst.created_at).as_secs_f32() < IRONEYE_WEAKNESS_BURST_SECONDS);
        self.expire_ironeye_weakness_marks(world_chr_man, config, now);
        self.refresh_ironeye_weakness_marks(world_chr_man, config, now);
        self.accumulate_ironeye_weakness_damage(world_chr_man, config, now);
    }

    fn refresh_ironeye_weakness_marks(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        config: &RoleConfig,
        now: Instant,
    ) {
        let trigger = config.effect(SP_IRONEYE_WEAKNESS_TRIGGER);
        let mut handles = Vec::new();
        for entry in world_chr_man.chr_inses_by_distance().iter() {
            let chr = unsafe { entry.chr_ins.as_ref() };
            if scholar_reject_reason(chr).is_some() || !chr_has_speffect(chr, trigger) {
                continue;
            }
            handles.push(chr.field_ins_handle);
        }

        for handle in handles {
            let Some(enemy) = world_chr_man.chr_ins_by_handle_mut(&handle) else {
                continue;
            };
            enemy.remove_speffect(trigger);
            if scholar_reject_reason(enemy).is_some() {
                continue;
            }
            let data = enemy.modules.as_ref().data.as_ref();
            let damage_module = damage_module_from_chr_ins(enemy);
            if damage_module == 0 || data.max_hp <= 0 {
                continue;
            }
            let threshold_damage =
                ((data.max_hp as f32) * IRONEYE_WEAKNESS_THRESHOLD_MAX_HP_RATE).ceil() as i32;
            let (diag_id, diag_hp, hp) = (enemy.character_id, data.max_hp, data.hp);
            apply_enemy_speffect(enemy, config.effect(SP_IRONEYE_WEAKNESS_ACTIVE));
            if NF_DIAG_COUNT.fetch_add(1, Ordering::Relaxed) < 64 {
                log_line(format!(
                    "[nightfarer] ironeye mark set on c{diag_id:04}: max hp {diag_hp}, burst threshold {threshold_damage}"
                ));
            }
            self.ironeye_weakness_marks
                .entry(handle)
                .and_modify(|mark| {
                    mark.damage_module = damage_module;
                    mark.threshold_damage = threshold_damage.max(1);
                    mark.expires_at = now + Duration::from_secs_f32(IRONEYE_WEAKNESS_DURATION);
                })
                .or_insert(IroneyeWeaknessMark {
                    damage_module,
                    last_hp: hp,
                    accumulated_damage: 0,
                    threshold_damage: threshold_damage.max(1),
                    expires_at: now + Duration::from_secs_f32(IRONEYE_WEAKNESS_DURATION),
                });
        }
    }

    /// Adds the HP each marked target lost since last frame. The damage hook's value field (`find_damage_candidate`)
    /// read 6-18 per hit where the real hits were far larger (user test 2026-11-19), so the mark follows the target's
    /// HP like the Duchess replay does; healing only moves the baseline.
    fn accumulate_ironeye_weakness_damage(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        config: &RoleConfig,
        now: Instant,
    ) {
        if self.ironeye_weakness_marks.is_empty() {
            return;
        }

        let mut broken = Vec::new();
        for (handle, mark) in self.ironeye_weakness_marks.iter_mut() {
            if now >= mark.expires_at {
                continue;
            }
            let Some(enemy) = world_chr_man.chr_ins_by_handle(handle) else {
                continue;
            };
            let hp = enemy.modules.as_ref().data.as_ref().hp;
            let lost = mark.last_hp - hp;
            mark.last_hp = hp;
            if lost <= 0 {
                continue;
            }
            mark.accumulated_damage = mark.accumulated_damage.saturating_add(lost);
            if NF_DIAG_COUNT.fetch_add(1, Ordering::Relaxed) < 64 {
                log_line(format!(
                    "[nightfarer] ironeye mark damage +{lost} (hp {hp}) -> {}/{}",
                    mark.accumulated_damage, mark.threshold_damage
                ));
            }
            if mark.accumulated_damage >= mark.threshold_damage {
                broken.push(*handle);
            }
        }

        broken.sort_by_key(|handle| (handle.selector.container(), handle.selector.index()));
        broken.dedup();
        for handle in broken {
            self.break_ironeye_weakness_mark(world_chr_man, config, handle);
        }
    }

    fn break_ironeye_weakness_mark(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        config: &RoleConfig,
        handle: FieldInsHandle,
    ) {
        if self.ironeye_weakness_marks.remove(&handle).is_none() {
            return;
        }
        log_line("[nightfarer] ironeye mark burst (880219 applied)");
        let burst_pos = world_chr_man.main_player.as_ref().and_then(|player| {
            world_chr_man
                .chr_ins_by_handle(&handle)
                .and_then(|target| ironeye_weakness_marker_screen_pos(player, target))
        });
        if let Some(enemy) = world_chr_man.chr_ins_by_handle_mut(&handle) {
            enemy.remove_speffect(config.effect(SP_IRONEYE_WEAKNESS_ACTIVE));
            apply_enemy_speffect(enemy, config.effect(SP_IRONEYE_WEAKNESS_BREAK));
        }
        if let Some(pos) = burst_pos {
            if self.ironeye_weakness_bursts.len() >= IRONEYE_WEAKNESS_MAX_BURSTS {
                self.ironeye_weakness_bursts.remove(0);
            }
            self.ironeye_weakness_bursts.push(IroneyeWeaknessBurst {
                pos,
                created_at: Instant::now(),
            });
        }
    }

    fn expire_ironeye_weakness_marks(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        config: &RoleConfig,
        now: Instant,
    ) {
        let mut expired = Vec::new();
        for (&handle, mark) in self.ironeye_weakness_marks.iter() {
            let invalid = world_chr_man
                .chr_ins_by_handle(&handle)
                .map_or(true, |enemy| scholar_reject_reason(enemy).is_some());
            if now >= mark.expires_at || invalid {
                expired.push(handle);
            }
        }
        for handle in expired {
            self.ironeye_weakness_marks.remove(&handle);
            if let Some(enemy) = world_chr_man.chr_ins_by_handle_mut(&handle) {
                enemy.remove_speffect(config.effect(SP_IRONEYE_WEAKNESS_ACTIVE));
            }
        }
    }

    fn clear_ironeye_weakness_marks(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        config: &RoleConfig,
    ) {
        for handle in self.ironeye_weakness_marks.drain().map(|(handle, _)| handle) {
            if let Some(enemy) = world_chr_man.chr_ins_by_handle_mut(&handle) {
                enemy.remove_speffect(config.effect(SP_IRONEYE_WEAKNESS_ACTIVE));
            }
        }
    }

    fn update_recluse_blood_song(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        now: Instant,
        damage_events: &[DamageHookEvent],
    ) {
        self.refresh_recluse_blood_brands(world_chr_man);
        self.recluse_blood_debug.branded = self.recluse_blood_brands.len();
        self.recluse_blood_debug.hook_events = damage_events.len();
        self.burst_recluse_blood_brands(world_chr_man, damage_events);
        self.queue_recluse_blood_damage_events(damage_events);
        self.apply_recluse_blood_song_rewards(world_chr_man, now);
    }

    /// NR's engine applies 706110 (VFX 503420 -> blood burst 462780, ported 208962780) to a Soulblood-branded enemy
    /// each time it is hit (NR BehaviorParam 100706110/100907110 name it); ER has no such hook, so the DLL does it.
    fn burst_recluse_blood_brands(&self, world_chr_man: &mut WorldChrMan, damage_events: &[DamageHookEvent]) {
        if damage_events.is_empty() || self.recluse_blood_brands.is_empty() {
            return;
        }
        let mut targets = Vec::new();
        for event in damage_events {
            if let Some((handle, _)) = self.recluse_blood_brands.iter().find(|(_, brand)| {
                brand.damage_module == event.target_damage_module && matches!(brand.kind, RecluseBloodBrandKind::Normal)
            }) {
                if !targets.contains(handle) {
                    targets.push(*handle);
                }
            }
        }
        for handle in targets {
            if let Some(enemy) = world_chr_man.chr_ins_by_handle_mut(&handle) {
                apply_enemy_speffect(enemy, SP_RECLUSE_BLOOD_SOUL_HIT_BURST);
            }
        }
    }

    fn queue_recluse_blood_damage_events(&mut self, damage_events: &[DamageHookEvent]) {
        self.recluse_blood_debug.queued = 0;
        if damage_events.is_empty() || self.recluse_blood_brands.is_empty() {
            self.recluse_blood_debug.pending = self.recluse_blood_pending_damage.len();
            return;
        }
        for event in damage_events.iter().copied() {
            if event.damage <= 0 {
                continue;
            }
            let Some(brand) = self
                .recluse_blood_brands
                .values()
                .find(|brand| brand.damage_module == event.target_damage_module)
            else {
                continue;
            };
            self.recluse_blood_pending_damage
                .push(RecluseBloodDamageEvent {
                    target_damage_module: event.target_damage_module,
                    damage: event.damage,
                    created_at: event.created_at,
                    brand_kind: brand.kind,
                });
            self.recluse_blood_debug.queued += 1;
        }
        self.recluse_blood_debug.pending = self.recluse_blood_pending_damage.len();
    }

    fn apply_recluse_blood_song_rewards(&mut self, world_chr_man: &mut WorldChrMan, now: Instant) {
        self.recluse_blood_debug.resolved = 0;
        self.recluse_blood_debug.expired = 0;
        if self.recluse_blood_pending_damage.is_empty() {
            return;
        }
        let Some((player_handle, player_team_type)) =
            world_chr_man.main_player.as_ref().map(|player| {
                (
                    player.chr_ins.field_ins_handle,
                    player.chr_ins.team_type,
                )
            })
        else {
            return;
        };

        let mut restores: HashMap<FieldInsHandle, (i32, i32)> = HashMap::new();
        let pending_events = std::mem::take(&mut self.recluse_blood_pending_damage);
        let mut retained = Vec::new();
        for event in pending_events {
            let age = (now - event.created_at).as_secs_f32();
            if age < RECLUSE_BLOOD_SOUL_DAMAGE_RESOLVE_DELAY {
                retained.push(event);
                continue;
            }
            if age > RECLUSE_BLOOD_SOUL_DAMAGE_EVENT_TTL {
                self.recluse_blood_debug.expired += 1;
                continue;
            }
            let Some(handle) = self
                .recluse_blood_brands
                .iter()
                .find(|(_, brand)| brand.damage_module == event.target_damage_module)
                .map(|(handle, _)| *handle)
            else {
                continue;
            };
            let Some(enemy) = world_chr_man.chr_ins_by_handle(&handle) else {
                self.recluse_blood_debug.expired += 1;
                continue;
            };
            let raw_attacker = enemy.last_hit_by;
            let attacker = if raw_attacker.is_empty() {
                player_handle
            } else {
                raw_attacker
            };
            let attacker_friendly = recluse_blood_attacker_is_friendly(
                world_chr_man,
                attacker,
                player_handle,
                player_team_type,
            );
            self.recluse_blood_debug.last_attacker_container = attacker.selector.container();
            self.recluse_blood_debug.last_attacker_index = attacker.selector.index();
            self.recluse_blood_debug.last_attacker_friendly = attacker_friendly;
            if !attacker_friendly {
                retained.push(event);
                continue;
            }
            let damage = event.damage.max(0);
            if damage <= 0 {
                continue;
            }
            let (hp_restore, fp_restore) = match event.brand_kind {
                RecluseBloodBrandKind::Normal => (
                    scale_i32(damage, RECLUSE_BLOOD_SOUL_HP_RESTORE_RATE),
                    scale_i32(damage, RECLUSE_BLOOD_SOUL_FP_RESTORE_RATE),
                ),
                RecluseBloodBrandKind::FixedFpOnly => {
                    if attacker != player_handle {
                        continue;
                    }
                    (
                        0,
                        fixed_fp_restore_for_player(
                            world_chr_man,
                            &mut self.recluse_blood_fixed_fp_accumulator,
                        ),
                    )
                }
            };
            self.recluse_blood_debug.last_damage = damage;
            self.recluse_blood_debug.last_hp_restore = hp_restore;
            self.recluse_blood_debug.last_fp_restore = fp_restore;
            self.recluse_blood_debug.resolved += 1;
            let entry = restores.entry(attacker).or_insert((0, 0));
            entry.0 = entry.0.saturating_add(hp_restore);
            entry.1 = entry.1.saturating_add(fp_restore);
        }
        self.recluse_blood_pending_damage = retained;
        self.recluse_blood_debug.pending = self.recluse_blood_pending_damage.len();

        for (attacker, (hp_restore, fp_restore)) in restores {
            if hp_restore > 0 {
                apply_hp_delta_by_handle(world_chr_man, attacker, hp_restore);
            }
            if fp_restore > 0 {
                apply_fp_delta_by_handle(world_chr_man, attacker, fp_restore);
            }
        }
    }

    fn refresh_recluse_blood_brands(&mut self, world_chr_man: &WorldChrMan) {
        let brand_sp_effect = role_config(Role::Recluse).effect(SP_RECLUSE_BLOOD_SOUL_BRAND);
        let fixed_fp_sp_effect = SP_RECLUSE_BLOOD_SOUL_FIXED_FP_BRAND;
        let mut seen = Vec::new();
        for entry in world_chr_man.chr_inses_by_distance().iter() {
            let enemy = unsafe { entry.chr_ins.as_ref() };
            if scholar_reject_reason(enemy).is_some() {
                continue;
            }
            let has_normal_brand = chr_has_speffect(enemy, brand_sp_effect);
            let has_fixed_fp_brand = chr_has_speffect(enemy, fixed_fp_sp_effect);
            if !has_normal_brand && !has_fixed_fp_brand {
                continue;
            }
            let damage_module = damage_module_from_chr_ins(enemy);
            if damage_module == 0 {
                continue;
            }
            let handle = enemy.field_ins_handle;
            let kind = if has_normal_brand {
                RecluseBloodBrandKind::Normal
            } else {
                RecluseBloodBrandKind::FixedFpOnly
            };
            self.recluse_blood_brands.insert(
                handle,
                RecluseBloodBrand {
                    damage_module,
                    kind,
                },
            );
            seen.push(handle);
        }
        self.recluse_blood_brands
            .retain(|handle, _| seen.contains(handle));
    }

    fn clear_duchess_replay(&mut self) {
        self.duchess_pending.clear();
        self.duchess_snapshots.clear();
        if let Ok(mut history) = DUCHESS_REPLAY_HISTORY.lock() { history.clear(); }
        if let Ok(mut ignores) = DUCHESS_REPLAY_IGNORES.lock() { ignores.clear(); }
    }

    fn update_duchess_replay_history(&mut self, world_chr_man: &WorldChrMan, role: Role, now: Instant) {
        if role != Role::Duchess {
            self.duchess_snapshots.clear();
            return;
        }

        let mut seen = Vec::new();
        for entry in world_chr_man.chr_inses_by_distance().iter() {
            let enemy = unsafe { entry.chr_ins.as_ref() };
            if scholar_reject_reason(enemy).is_some() {
                continue;
            }
            let damage_module = damage_module_from_chr_ins(enemy);
            if damage_module == 0 {
                continue;
            }
            let snapshot = duchess_replay_snapshot(enemy);
            if let Some(previous) = self.duchess_snapshots.get(&damage_module).copied() {
                let payload = snapshot.payload_since(previous);
                if payload.has_effect() {
                    record_duchess_replay_event(damage_module, payload, now);
                }
            }
            self.duchess_snapshots.insert(damage_module, snapshot);
            seen.push(damage_module);
        }
        self.duchess_snapshots
            .retain(|damage_module, _| seen.contains(damage_module));
    }

    fn update_scholar_sympathy(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        role: Role,
        active_effects: &[i32],
        locked_on_enemy: FieldInsHandle,
        now: Instant,
    ) {
        self.prune_scholar_damage_numbers(now);
        self.prune_scholar_native_damage_ignores(now);
        if role != Role::Scholar {
            self.scholar_link_dotted.clear();
            self.scholar_sympathy_hp.clear();
            self.scholar_damage_numbers.clear();
            self.scholar_native_damage_ignores.clear();
            return;
        }

        let config = role_config(Role::Scholar);
        let links = collect_scholar_links(world_chr_man, config, active_effects);
        self.apply_scholar_link_dot(world_chr_man, &links);
        if links.is_empty() {
            self.scholar_sympathy_hp.clear();
            return;
        }

        self.apply_scholar_sympathy_hp_losses(world_chr_man, &links, locked_on_enemy, now);
        self.apply_scholar_sympathy_heals(world_chr_man, &links, now);
        self.refresh_scholar_sympathy_hp(world_chr_man, &links);
    }

    /// build.md B80: NR relic 7036400 "keep damaging the enemies linked by the ultimate": NR's ultimate bullet 7410 gives
    /// 7036401 (20 s, 15 HP/s) to the enemies carrying the link state 2222. The link here is the DLL's own
    /// (SP_SCHOLAR_SYMPATHY_ENEMY), so each newly linked enemy gets 7036401 once (closure-plan-relics clears its
    /// state condition).
    fn apply_scholar_link_dot(&mut self, world_chr_man: &mut WorldChrMan, links: &[ScholarLink]) {
        let enemies: Vec<FieldInsHandle> = links
            .iter()
            .filter(|link| matches!(link.kind, ScholarLinkKind::Enemy))
            .map(|link| link.handle)
            .collect();
        self.scholar_link_dotted.retain(|handle| enemies.contains(handle));
        for handle in enemies {
            if self.scholar_link_dotted.contains(&handle) {
                continue;
            }
            if let Some(enemy) = world_chr_man.chr_ins_by_handle_mut(&handle) {
                apply_enemy_speffect(enemy, RELIC_SCHOLAR_LINK_DOT);
                self.scholar_link_dotted.push(handle);
            }
        }
    }

    fn prune_scholar_damage_numbers(&mut self, now: Instant) {
        self.scholar_damage_numbers
            .retain(|number| (now - number.created_at).as_secs_f32() < SCHOLAR_DAMAGE_NUMBER_SECONDS);
    }

    fn prune_scholar_native_damage_ignores(&mut self, now: Instant) {
        self.scholar_native_damage_ignores
            .retain(|_, (_, expires_at)| *expires_at > now);
    }

    fn apply_scholar_sympathy_hp_losses(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        links: &[ScholarLink],
        locked_on_enemy: FieldInsHandle,
        now: Instant,
    ) {
        for source in links {
            let Some(previous_hp) = self.scholar_sympathy_hp.get(&source.handle).copied() else {
                continue;
            };
            let mut damage = previous_hp - source.hp;
            if damage <= 0 {
                continue;
            }
            damage -= self.consume_scholar_native_damage_ignore(source.handle, damage);
            if damage <= 0 {
                continue;
            }

            match source.kind {
                ScholarLinkKind::Enemy => {
                    self.apply_scholar_sympathy_enemy_damage(
                        world_chr_man,
                        links,
                        source,
                        damage,
                        now,
                    );
                }
                ScholarLinkKind::SelfLink => {
                    self.apply_scholar_sympathy_self_counter(
                        world_chr_man,
                        links,
                        source,
                        damage,
                        locked_on_enemy,
                        now,
                    );
                }
                ScholarLinkKind::Ally => {
                    self.apply_scholar_sympathy_ally_counter(
                        world_chr_man,
                        links,
                        source,
                        damage,
                        now,
                    );
                }
            }
        }
    }

    fn apply_scholar_sympathy_enemy_damage(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        links: &[ScholarLink],
        source: &ScholarLink,
        damage: i32,
        now: Instant,
    ) {
        let spread_damage = scholar_scaled_amount(damage, SCHOLAR_SYMPATHY_DAMAGE_SPREAD_RATE);
        if spread_damage > 0 {
            for enemy in links
                .iter()
                .filter(|link| link.kind == ScholarLinkKind::Enemy && link.handle != source.handle)
            {
                self.apply_scholar_popup_damage(world_chr_man, enemy.handle, spread_damage, now);
            }
        }

        let ally_heal = scholar_scaled_amount(damage, SCHOLAR_SYMPATHY_ATTACK_HEAL_RATE);
        if ally_heal > 0 {
            for ally in links.iter().filter(|link| scholar_link_is_friendly(*link)) {
                apply_hp_delta_by_handle(world_chr_man, ally.handle, ally_heal);
            }
        }
    }

    fn apply_scholar_sympathy_self_counter(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        links: &[ScholarLink],
        source: &ScholarLink,
        damage: i32,
        locked_on_enemy: FieldInsHandle,
        now: Instant,
    ) {
        let Some(attacker) = scholar_counter_attacker(
            world_chr_man,
            links,
            source.handle,
            source.last_hit_by,
            (!locked_on_enemy.is_empty()).then_some(locked_on_enemy),
        ) else {
            return;
        };
        let counter_damage = scholar_scaled_amount(damage, SCHOLAR_SYMPATHY_COUNTER_RATE);
        if counter_damage <= 0 {
            return;
        }
        self.apply_scholar_popup_damage(world_chr_man, attacker, counter_damage, now);
    }

    fn apply_scholar_sympathy_ally_counter(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        links: &[ScholarLink],
        source: &ScholarLink,
        damage: i32,
        now: Instant,
    ) {
        let Some(attacker) = scholar_counter_attacker(
            world_chr_man,
            links,
            source.handle,
            source.last_hit_by,
            None,
        ) else {
            return;
        };
        let counter_damage = scholar_scaled_amount(damage, SCHOLAR_SYMPATHY_COUNTER_RATE);
        if counter_damage <= 0 {
            return;
        }
        self.apply_scholar_popup_damage(world_chr_man, attacker, counter_damage, now);
    }

    fn apply_scholar_sympathy_heals(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        links: &[ScholarLink],
        now: Instant,
    ) {
        for source in links.iter().filter(|link| scholar_link_is_friendly(*link)) {
            let Some(previous_hp) = self.scholar_sympathy_hp.get(&source.handle).copied() else {
                continue;
            };
            let restored = source.hp - previous_hp;
            if restored <= 0 {
                continue;
            }

            let ally_heal = scholar_scaled_amount(restored, SCHOLAR_SYMPATHY_HEAL_SPREAD_RATE);
            if ally_heal > 0 {
                for ally in links
                    .iter()
                    .filter(|link| scholar_link_is_friendly(*link) && link.handle != source.handle)
                {
                    apply_hp_delta_by_handle(world_chr_man, ally.handle, ally_heal);
                }
            }

            let enemy_damage = scholar_scaled_amount(restored, SCHOLAR_SYMPATHY_HEAL_DAMAGE_RATE);
            if enemy_damage > 0 {
                for enemy in links
                    .iter()
                    .filter(|link| link.kind == ScholarLinkKind::Enemy)
                {
                    self.apply_scholar_popup_damage(world_chr_man, enemy.handle, enemy_damage, now);
                }
            }
        }
    }

    fn apply_scholar_popup_damage(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        handle: FieldInsHandle,
        damage: i32,
        now: Instant,
    ) {
        if damage <= 0 {
            return;
        }
        // B69 (co-op): enemies this machine does not own take the damage as carrier bullets (coop.rs).
        if world_chr_man.chr_ins_by_handle(&handle).is_some_and(coop_chr_native) {
            coop_queue_hp_damage(handle, damage);
            self.add_scholar_speffect_damage_ignore(handle, now);
            self.push_scholar_damage_number(world_chr_man, handle, damage, now);
            return;
        }
        if self.apply_scholar_speffect_damage(world_chr_man, handle, damage, now) {
            return;
        }
        let applied = -apply_hp_delta_by_handle(world_chr_man, handle, -damage);
        if applied <= 0 {
            return;
        }
        self.push_scholar_damage_number(world_chr_man, handle, applied, now);
    }

    fn apply_scholar_speffect_damage(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        handle: FieldInsHandle,
        damage: i32,
        now: Instant,
    ) -> bool {
        if set_scholar_sympathy_speffect_damage(damage)
            && apply_scholar_sympathy_damage_speffect(world_chr_man, handle)
        {
            self.add_scholar_speffect_damage_ignore(handle, now);
            true
        } else {
            false
        }
    }

    fn push_scholar_damage_number(
        &mut self,
        world_chr_man: &WorldChrMan,
        handle: FieldInsHandle,
        amount: i32,
        now: Instant,
    ) {
        let Some(pos) = scholar_damage_number_pos(world_chr_man, handle) else {
            return;
        };
        if self.scholar_damage_numbers.len() >= SCHOLAR_DAMAGE_NUMBER_MAX {
            self.scholar_damage_numbers.remove(0);
        }
        let seed = (self.scholar_damage_numbers.len() % 5) as f32;
        self.scholar_damage_numbers.push(ScholarDamageNumber {
            pos,
            amount,
            created_at: now,
            seed,
        });
    }

    fn add_scholar_speffect_damage_ignore(&mut self, handle: FieldInsHandle, now: Instant) {
        let expires_at = now + Duration::from_secs_f32(SCHOLAR_SPEFFECT_DAMAGE_IGNORE_SECONDS);
        self.scholar_native_damage_ignores
            .entry(handle)
            .and_modify(|(amount, existing_expires_at)| {
                *amount = i32::MAX / 4;
                *existing_expires_at = expires_at;
            })
            .or_insert((i32::MAX / 4, expires_at));
    }

    fn consume_scholar_native_damage_ignore(
        &mut self,
        handle: FieldInsHandle,
        damage: i32,
    ) -> i32 {
        let Some((ignored, _)) = self.scholar_native_damage_ignores.get_mut(&handle) else {
            return 0;
        };
        let consumed = damage.min(*ignored);
        *ignored -= consumed;
        if *ignored <= 0 {
            self.scholar_native_damage_ignores.remove(&handle);
        }
        consumed
    }

    fn refresh_scholar_sympathy_hp(&mut self, world_chr_man: &WorldChrMan, links: &[ScholarLink]) {
        let mut next = HashMap::new();
        for link in links {
            if let Some(hp) = hp_by_handle(world_chr_man, link.handle) {
                next.insert(link.handle, hp);
            }
        }
        self.scholar_sympathy_hp = next;
    }

    fn consume_inputs(
        &mut self,
        player: &mut eldenring::cs::PlayerIns,
        config: &RoleConfig,
        active_effects: &[i32],
        locked_element: Option<RecluseElement>,
        locked_damage_module: Option<usize>,
        world_chr_man: *mut WorldChrMan,
        now: Instant,
    ) {
        let skill_used = consume_event_effect(player, active_effects, config, SP_SKILL_USED);
        let recluse_released = config.role == Role::Recluse
            && consume_effect(player, active_effects, config.effect(SP_RECLUSE_RELEASED));
        let _skill_used_second =
            consume_event_effect(player, active_effects, config, SP_SKILL_USED_SECOND);
        let skill_used_enhanced = consume_effect(
            player,
            active_effects,
            config.effect(SP_SKILL_USED_ENHANCED),
        );
        let skill_cancel = consume_effect(player, active_effects, config.effect(SP_SKILL_CANCEL));
        let ultimate_charged_used =
            consume_event_effect(player, active_effects, config, SP_ULTIMATE_CHARGED_USED);
        let ultimate_uncharged_used =
            consume_event_effect(player, active_effects, config, SP_ULTIMATE_UNCHARGED_USED);
        let mut undertaker_free_ultimate_trigger = config.role == Role::Undertaker
            && consume_effect(
                player,
                active_effects,
                config.effect(SP_UNDERTAKER_ULTIMATE_FREE_TRIGGER),
            );
        // build.md B68: an ally's ultimate broadcast (NR 7490 -> 709300) reached the local Undertaker.
        if config.role == Role::Undertaker
            && consume_effect(player, active_effects, SP_ULTIMATE_BROADCAST)
        {
            let since_own = self
                .undertaker_last_own_ultimate
                .map(|t| now.saturating_duration_since(t));
            let opens = undertaker_broadcast_opens_window(since_own);
            log_line(format!(
                "[nightfarer] ultimate broadcast 709300 on the Undertaker: {} (own ultimate {} ago)",
                if opens { "free-ultimate window 4 s" } else { "ignored, own broadcast" },
                since_own.map_or("never".to_string(), |d| format!("{:.2} s", d.as_secs_f32()))
            ));
            undertaker_free_ultimate_trigger |= opens;
        }
        let executor_ultimate_cancel = config.role == Role::Executor
            && consume_effect(
                player,
                active_effects,
                config.effect(SP_EXECUTOR_ULTIMATE_CANCEL),
            );
        let ultimate_kill_gain =
            consume_event_effect(player, active_effects, config, SP_ULTIMATE_KILL_GAIN);
        let ultimate_critical_gain =
            consume_event_effect(player, active_effects, config, SP_ULTIMATE_CRITICAL_GAIN);
        let scholar_apply_self = config.role == Role::Scholar
            && consume_effect(player, active_effects, config.effect(SP_SCHOLAR_APPLY_SELF));
        let scholar_apply_enemy = config.role == Role::Scholar
            && consume_effect(
                player,
                active_effects,
                config.effect(SP_SCHOLAR_APPLY_ENEMY),
            );

        if scholar_apply_self {
            self.apply_scholar_self_effect(player, config);
        }
        if scholar_apply_enemy {
            self.apply_scholar_enemy_effect(world_chr_man, config);
        }
        if scholar_apply_self || scholar_apply_enemy {
            self.clear_scholar_observations();
        }
        if ultimate_kill_gain && self.executor_transform_end.is_none() && self.kill_gain_ready(now)
        {
            self.gain_ultimate(ULTIMATE_BIG_GAIN);
            self.last_kill_gain = now;
        }
        if ultimate_critical_gain
            && self.executor_transform_end.is_none()
            && self.critical_gain_ready(now)
        {
            self.gain_ultimate(ULTIMATE_BIG_GAIN);
            self.last_critical_gain = now;
        }
        if executor_ultimate_cancel && self.executor_transform_end.is_some() {
            self.executor_transform_end = None;
            self.ultimate = 0.0;
        }
        if undertaker_free_ultimate_trigger {
            self.undertaker_free_ultimate_end =
                Some(now + Duration::from_secs_f32(UNDERTAKER_FREE_ULTIMATE_SECONDS));
        }
        if recluse_released {
            self.clear_recluse_magic(player, config);
        }

        let skill_use_allowed = if config.role == Role::Recluse {
            skill_used && self.recluse_absorb_ready(now)
        } else {
            skill_used && self.skill_consume_ready(now)
        };
        let skill_enhanced_use_allowed = skill_used_enhanced && self.skill_consume_ready(now);
        if skill_use_allowed || skill_enhanced_use_allowed {
            self.last_skill_consume = now;
        }

        match config.skill_kind {
            SkillKind::NoCooldown => {
                if config.role == Role::Recluse && skill_use_allowed {
                    self.handle_recluse_skill(
                        player,
                        config,
                        locked_element,
                        locked_damage_module,
                        now,
                    );
                }
            }
            SkillKind::Timed => {
                if skill_use_allowed {
                    let had_skill_charge = self.skill_ready_count(config) > 0;
                    spend_skill_charge(&mut self.skill_layers, config.skill_charges);
                    // Transplantation B57: Restage readiness is gated once, by the HKS (NF_ExecDejavu -> NF_SkillReady:
                    // release builds need this gauge's 880001; test builds skip it, NF_TEST_IGNORE_READY). Dropping the
                    // replay here as well made every test-build press inside the 12 s gauge (and the first 12 s after a
                    // role switch) play the Restage clip with no replay and no phantom.
                    if config.role == Role::Duchess {
                        log_line(format!(
                            "[nightfarer] duchess skill used: charge available {had_skill_charge} -> replay"
                        ));
                        self.handle_duchess_skill(player, world_chr_man, now);
                    }
                }
            }
            SkillKind::UndertakerBuff => {
                // build.md B58 (user test 2026-11-20: every trance but one ended at once as "skill held again", with no
                // second press in the log): NR ends a running trance when the skill is pressed again. The HKS hold
                // level (884002) is no longer trusted for that; the DLL ends its buff on a new ERNativeUI press edge
                // made at least UNDERTAKER_REPRESS_GRACE after the start (the press that started it is absorbed), and
                // the core follows the buff (NF_UtTick "DLL buff ended").
                let edges = crate::nightfarer_input::skill_press_edges();
                let mut repressed = false;
                if self.undertaker_buff_end.is_some() && edges > self.undertaker_press_mark {
                    if now.duration_since(self.undertaker_buff_start) >= UNDERTAKER_REPRESS_GRACE {
                        repressed = true;
                    }
                    self.undertaker_press_mark = edges;
                }
                if self.undertaker_buff_end.is_some() && repressed {
                    log_line(format!(
                        "[nightfarer] undertaker trance buff ended by a new skill press after {:.2} s",
                        now.duration_since(self.undertaker_buff_start).as_secs_f32()
                    ));
                    self.undertaker_buff_end = None;
                    self.skill_layers = [0.0, 0.0];
                    clear_undertaker_skill_effects(player);
                } else if self.undertaker_buff_end.is_some() {
                    if skill_use_allowed || skill_cancel {
                        log_line(format!(
                            "[nightfarer] undertaker trance buff ended early (cancel 880914 {skill_cancel}, skill use {skill_use_allowed}, frame {})",
                            crate::nightfarer_input::frame()
                        ));
                        self.undertaker_buff_end = None;
                        self.skill_layers = [0.0, 0.0];
                        clear_undertaker_skill_effects(player);
                    }
                } else if skill_enhanced_use_allowed || skill_use_allowed {
                    // Transplantation B57: the HKS core is the only readiness gate (NF_ExecTrance -> NF_SkillReady: release
                    // builds need this gauge's 880001, test builds skip it). Every trance it starts is taken here, so the
                    // buff row (8 / 15 s, the trance clock) and the HUD drain run for normal and enhanced trances alike
                    // and the gauge recharges only after the end (NR). B56 left test-build trances with a part gauge
                    // untimed and undrawn.
                    let gauge = self.skill_layers[0];
                    let effect = self.begin_undertaker_skill(skill_enhanced_use_allowed, now);
                    log_line(format!(
                        "[nightfarer] undertaker trance buff start {effect} (gauge was {gauge:.2}, frame {})",
                        crate::nightfarer_input::frame()
                    ));
                    clear_undertaker_skill_effects(player);
                    player.apply_speffect(effect, true);
                }
            }
        }

        if ultimate_charged_used {
            if config.role == Role::Undertaker {
                self.undertaker_last_own_ultimate = Some(now);
            }
            if config.role == Role::Executor {
                if self.executor_transform_end.is_none() {
                    self.executor_transform_end =
                        Some(now + Duration::from_secs_f32(EXECUTOR_TRANSFORM_SECONDS));
                    self.ultimate = 1.0;
                }
            } else if config.role == Role::Undertaker && self.undertaker_free_ultimate_active(now) {
                self.undertaker_free_ultimate_end = None;
            } else {
                self.ultimate = 0.0;
            }
        }
        if ultimate_uncharged_used && config.discounted_ultimate {
            self.spend_discounted_ultimate(config, now);
        }
    }

    fn apply_scholar_self_effect(
        &mut self,
        player: &mut eldenring::cs::PlayerIns,
        config: &RoleConfig,
    ) {
        if let Some(stage) = self.best_scholar_stage() {
            clear_scholar_self_outputs(player, config);
            player.apply_speffect(
                config.effect(SP_SCHOLAR_SELF_STAGE_BASE + stage as i32 - 1),
                true,
            );
        }
    }

    fn apply_scholar_enemy_effect(&mut self, world_chr_man: *mut WorldChrMan, config: &RoleConfig) {
        let Some(world_chr_man) = (unsafe { world_chr_man.as_mut() }) else {
            return;
        };
        let targets = self.scholar_enemy_effect_targets();
        self.clear_scholar_enemy_effects(world_chr_man, config);
        for (handle, stage) in targets {
            let Some(enemy) = world_chr_man.chr_ins_by_handle_mut(&handle) else {
                continue;
            };
            if scholar_reject_reason(enemy).is_some() {
                continue;
            }
            clear_scholar_enemy_outputs(enemy, config);
            apply_enemy_speffect(enemy, config.effect(SP_SCHOLAR_ENEMY_STAGE_BASE + stage as i32 - 1));
            self.scholar_enemy_effect_targets.push(handle);
        }
    }

    fn scholar_enemy_effect_targets(&self) -> Vec<(FieldInsHandle, usize)> {
        self.scholar_targets
            .iter()
            .filter_map(|(handle, target)| {
                if handle.is_empty() {
                    return None;
                }
                target.stage().map(|stage| (*handle, stage))
            })
            .collect()
    }

    fn clear_scholar_enemy_effects(
        &mut self,
        world_chr_man: &mut WorldChrMan,
        config: &RoleConfig,
    ) {
        for handle in self.scholar_enemy_effect_targets.drain(..) {
            if let Some(enemy) = world_chr_man.chr_ins_by_handle_mut(&handle) {
                clear_scholar_enemy_outputs(enemy, config);
            }
        }
    }

    fn clear_scholar_observations(&mut self) {
        self.scholar_targets.clear();
        self.scholar_debug = ScholarScanDebug::default();
    }

    fn best_scholar_stage(&self) -> Option<usize> {
        self.best_scholar_target()
            .and_then(|(_, target)| target.stage())
    }

    fn best_scholar_target(&self) -> Option<(FieldInsHandle, ScholarTargetState)> {
        self.scholar_targets
            .iter()
            .filter(|(_, target)| target.progress > 0.0)
            .max_by(|(_, a), (_, b)| {
                a.progress
                    .partial_cmp(&b.progress)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(key, target)| (*key, *target))
    }

    fn handle_recluse_skill(
        &mut self,
        player: &mut eldenring::cs::PlayerIns,
        config: &RoleConfig,
        locked_element: Option<RecluseElement>,
        locked_damage_module: Option<usize>,
        now: Instant,
    ) {
        if self.recluse_ready_magic.is_some() {
            return;
        }

        let Some(element) = locked_element else {
            return;
        };

        self.push_recluse_element(element);
        self.last_recluse_absorb = now;
        if let Some(damage_module) = locked_damage_module {
            clear_recluse_damage_element(damage_module);
        }
        self.recluse_lock_element = None;
        self.recluse_lock_damage_module = None;
        self.recluse_lock_pos = None;
        self.recluse_lock_debug_points = [None; 5];
        self.recluse_ready_magic = self
            .recluse_slots_full()
            .then(|| self.recluse_magic_index())
            .flatten();
        clear_recluse_absorb_outputs(player, config);
        player.apply_speffect(config.effect(SP_RECLUSE_RESTORE_FP), true);
        player.apply_speffect(config.effect(element.absorb_effect_offset()), true);
        // build.md B80: NR ExecElementalAbsorption_TerraMagicus applies 7032801 on an absorbed residue unless it is on
        // already; 7032801 runs only with the relic state 2205 (passive 7032800) and casts Terra Magica (869050000).
        if !chr_has_speffect(&player.chr_ins, RELIC_RECLUSE_TERRA_MAGICA) {
            player.apply_speffect(RELIC_RECLUSE_TERRA_MAGICA, true);
            // B81: NR's 7032802 waited for its absorption state 2263 (rows 706000-706003, not used by GA); the DLL casts
            // it here, once per 30 s marker
            if relic_passives(config.role).contains(&7032800) {
                player.apply_speffect(RELIC_RECLUSE_TERRA_MAGICA_CAST, true);
                log_line("[nightfarer] relic: recluse residue -> Terra Magica 7032802".to_string());
            }
        }
        if let Some(magic_index) = self.recluse_ready_magic {
            clear_recluse_magic_outputs(player, config);
            player.apply_speffect(
                config.effect(SP_RECLUSE_MIXED_MAGIC_BASE + magic_index as i32 - 1),
                true,
            );
        }
        self.recluse_outputs_clear_at =
            Some(now + Duration::from_secs_f32(RECLUSE_TRANSIENT_OUTPUT_SECONDS));
    }

    fn handle_duchess_skill(
        &mut self,
        player: &mut eldenring::cs::PlayerIns,
        world_chr_man: *mut WorldChrMan,
        now: Instant,
    ) {
        let Some(world_chr_man) = (unsafe { world_chr_man.as_mut() }) else {
            return;
        };
        let player_pos = player.chr_ins.modules.as_ref().physics.as_ref().position;
        let mut targets = Vec::new();

        for entry in world_chr_man.chr_inses_by_distance().iter() {
            let enemy = unsafe { entry.chr_ins.as_ref() };
            if scholar_reject_reason(enemy).is_some() {
                continue;
            }
            let enemy_pos = scholar_chr_physics_position(enemy);
            if distance_havok(player_pos, enemy_pos) > DUCHESS_REPLAY_RADIUS {
                continue;
            }
            let damage_module = damage_module_from_chr_ins(enemy);
            let events = duchess_replay_events_for(damage_module, duchess_replay_window_start(now), now);
            if !events.is_empty() {
                schedule_duchess_hits(&mut self.duchess_pending, enemy.field_ins_handle, &events, now);
                targets.push(enemy.field_ins_handle);
            }
        }

        log_line(format!(
            "[nightfarer] duchess replay: {} target(s) with damage in the last window (radius {:.0} m)",
            targets.len(),
            DUCHESS_REPLAY_RADIUS
        ));
        self.duchess_pending.sort_by_key(|hit| hit.due);
        duchess_phantom_begin(&targets, now);
    }

    fn apply_duchess_replay(
        world_chr_man: &mut WorldChrMan,
        handle: FieldInsHandle,
        damage_module: usize,
        payload: DuchessReplayPayload,
    ) {
        if !payload.has_effect() {
            return;
        }
        // B69 (co-op): an enemy this machine does not own gets the HP part as carrier bullets; status build-up and
        // posture damage have no native carrier yet and are skipped there.
        let Some(enemy) = world_chr_man.chr_ins_by_handle_mut(&handle) else { return };
        if damage_module_from_chr_ins(enemy) != damage_module || enemy.modules.data.hp <= 0 {
            return;
        }
        if coop_chr_native(enemy) {
            if payload.hp_damage > 0 {
                coop_queue_hp_damage(handle, payload.hp_damage);
                add_duchess_replay_ignore(damage_module, DuchessReplayPayload {
                    hp_damage: payload.hp_damage, ..Default::default()
                });
            }
            coop_native_log(format!(
                "[coop] Duchess restage on a remote enemy: HP {} as carriers, status/posture skipped",
                payload.hp_damage
            ));
            return;
        }
        if set_duchess_replay_speffect(payload) {
            add_duchess_replay_ignore(damage_module, payload);
            enemy.apply_speffect(SP_DUCHESS_REPLAY_DAMAGE, true);
        } else {
            let hp_damage = -apply_chr_hp_delta(enemy, -payload.hp_damage);
            add_duchess_replay_ignore(damage_module, DuchessReplayPayload {
                hp_damage, status: [0; 7], super_armor_damage: payload.super_armor_damage,
            });
        }
        apply_duchess_replay_posture_damage(enemy, payload);
    }

    fn clear_recluse_magic(&mut self, player: &mut eldenring::cs::PlayerIns, config: &RoleConfig) {
        self.recluse_elements = [None, None, None];
        self.recluse_ready_magic = None;
        clear_recluse_magic_outputs(player, config);
    }

    fn push_recluse_element(&mut self, element: RecluseElement) {
        if let Some(slot) = self.recluse_elements.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(element);
        }
    }

    fn recluse_slots_full(&self) -> bool {
        self.recluse_elements.iter().all(Option::is_some)
    }

    fn recluse_magic_index(&self) -> Option<usize> {
        let mask = self
            .recluse_elements
            .iter()
            .flatten()
            .fold(0, |mask, element| mask | element.mask());
        match mask {
            0b1011 => Some(1),  // Fire + Magic + Holy
            0b1110 => Some(2),  // Lightning + Fire + Holy
            0b1101 => Some(3),  // Magic + Lightning + Holy
            0b0010 => Some(4),  // Fire
            0b0001 => Some(5),  // Magic
            0b0100 => Some(6),  // Lightning
            0b1000 => Some(7),  // Holy
            0b0011 => Some(8),  // Fire + Magic
            0b0110 => Some(9),  // Lightning + Fire
            0b1010 => Some(10), // Fire + Holy
            0b0101 => Some(11), // Lightning + Magic
            0b1001 => Some(12), // Magic + Holy
            0b1100 => Some(13), // Holy + Lightning
            0b0111 => Some(14), // Magic + Lightning + Fire
            _ => None,
        }
    }

    fn clear_recluse_transient_outputs(
        &mut self,
        player: &mut eldenring::cs::PlayerIns,
        config: &RoleConfig,
        now: Instant,
    ) {
        if config.role != Role::Recluse {
            return;
        }
        if self
            .recluse_outputs_clear_at
            .is_some_and(|clear_at| (clear_at - now).as_secs_f32() <= 0.0)
        {
            clear_recluse_absorb_outputs(player, config);
            self.recluse_outputs_clear_at = None;
        }
    }

    fn skill_consume_ready(&self, now: Instant) -> bool {
        (now - self.last_skill_consume).as_secs_f32() >= SKILL_CONSUME_INTERVAL
    }

    fn recluse_absorb_ready(&self, now: Instant) -> bool {
        (now - self.last_recluse_absorb).as_secs_f32() >= RECLUSE_ABSORB_INTERVAL
    }

    fn hit_gain_ready(&self, now: Instant) -> bool {
        (now - self.last_hit_gain).as_secs_f32() >= ULTIMATE_HIT_GAIN_INTERVAL
    }

    /// build.md B88: spend the uncharged/air cost once per marker window (the TAE re-applies the marker every frame of
    /// its 0.1 s window, which used to drain the gauge in a few frames).
    fn spend_discounted_ultimate(&mut self, config: &RoleConfig, now: Instant) {
        if (now - self.last_ultimate_discount).as_secs_f32() < ULTIMATE_DISCOUNT_INTERVAL {
            return;
        }
        self.last_ultimate_discount = now;
        self.ultimate = (self.ultimate - config.ultimate_full_cost).clamp(0.0, 1.0);
    }

    fn kill_gain_ready(&self, now: Instant) -> bool {
        (now - self.last_kill_gain).as_secs_f32() >= ULTIMATE_KILL_GAIN_INTERVAL
    }

    fn critical_gain_ready(&self, now: Instant) -> bool {
        (now - self.last_critical_gain).as_secs_f32() >= ULTIMATE_CRITICAL_GAIN_INTERVAL
    }

    fn sync_output_speffects(&self, player: &mut eldenring::cs::PlayerIns, config: &RoleConfig) {
        let skill_ready_count = self.skill_ready_count(config);
        set_effect(
            player,
            shared_effect(SP_SKILL_READY_1),
            skill_ready_count >= 1,
        );
        set_effect(
            player,
            shared_effect(SP_SKILL_READY_2),
            config.skill_charges >= 2 && skill_ready_count >= 2,
        );

        set_effect(
            player,
            shared_effect(SP_ULTIMATE_READY),
            self.ultimate_ready(config),
        );
        // build.md B68: free-ultimate window marker for the HKS core (applied/removed on change only).
        let free_window =
            config.role == Role::Undertaker && self.undertaker_free_ultimate_end.is_some();
        if free_window != chr_has_speffect(&player.chr_ins, SP_UNDERTAKER_FREE_ULT_WINDOW) {
            set_effect(player, SP_UNDERTAKER_FREE_ULT_WINDOW, free_window);
        }
        // build.md B80: relic passives stay on for the hero's whole session (applied on change only).
        for &effect in relic_passives(config.role) {
            set_effect(player, effect, true);
        }
    }

    fn snapshot(
        &self,
        world_chr_man: &WorldChrMan,
        config: &RoleConfig,
        action_pressed: bool,
        now: Instant,
        hud_visible: bool,
    ) -> HudSnapshot {
        let skill_ready_count = self.skill_ready_count(config);
        let skill_top_down =
            config.skill_kind == SkillKind::UndertakerBuff && self.undertaker_buff_end.is_some();
        let skill_count = (config.skill_charges >= 2).then_some(skill_ready_count);
        let ultimate_ready = self.ultimate_ready(config);
        let ultimate_top_down =
            config.role == Role::Executor && self.executor_transform_end.is_some();
        let undertaker_free_ultimate_active =
            config.role == Role::Undertaker && self.undertaker_free_ultimate_active(now);

        let mut skill_layers = self.skill_layers;
        if config.skill_kind == SkillKind::UndertakerBuff {
            if let Some(end) = self.undertaker_buff_end {
                let remaining = (end - now).as_secs_f32();
                skill_layers = [
                    (remaining / self.undertaker_buff_duration).clamp(0.0, 1.0),
                    0.0,
                ];
            }
        }
        let mut scholar_targets = [ScholarTargetSnapshot::default(); SCHOLAR_SCAN_MAX_TARGETS];
        let mut scholar_damage_numbers =
            [ScholarDamageNumberSnapshot::default(); SCHOLAR_DAMAGE_NUMBER_MAX];
        let mut ironeye_weakness_marks =
            [IroneyeWeaknessSnapshot::default(); IRONEYE_WEAKNESS_MAX_TARGETS];
        let mut ironeye_weakness_bursts =
            [IroneyeWeaknessBurstSnapshot::default(); IRONEYE_WEAKNESS_MAX_BURSTS];
        let mut revenant_summons = [RevenantSummonSnapshot::default(); REVENANT_SUMMON_COUNT];
        if config.role == Role::Revenant {
            for (index, summon) in revenant_summons.iter_mut().enumerate() {
                *summon = RevenantSummonSnapshot {
                    active: self.revenant_active_summon == Some(index),
                    hp_ratio: self.revenant_summon_hp[index].clamp(0.0, 1.0),
                };
            }
        }
        if config.role == Role::Ironeye {
            if let Some(player) = world_chr_man.main_player.as_ref() {
                for (slot, (handle, mark)) in ironeye_weakness_marks
                    .iter_mut()
                    .zip(self.ironeye_weakness_marks.iter())
                {
                    let Some(pos) = world_chr_man
                        .chr_ins_by_handle(handle)
                        .and_then(|target| ironeye_weakness_marker_screen_pos(player, target))
                    else {
                        continue;
                    };
                    *slot = IroneyeWeaknessSnapshot {
                        active: true,
                        pos,
                        progress: (mark.accumulated_damage as f32 / mark.threshold_damage as f32)
                            .clamp(0.0, 1.0),
                        remaining: (mark.expires_at - now).as_secs_f32().max(0.0),
                    };
                }
            }
            for (slot, burst) in ironeye_weakness_bursts
                .iter_mut()
                .zip(self.ironeye_weakness_bursts.iter())
            {
                let age = (now - burst.created_at).as_secs_f32();
                if age >= IRONEYE_WEAKNESS_BURST_SECONDS {
                    continue;
                }
                *slot = IroneyeWeaknessBurstSnapshot {
                    active: true,
                    pos: burst.pos,
                    age,
                };
            }
        }
        if config.role == Role::Scholar {
            for (slot, target) in scholar_targets.iter_mut().zip(
                self.scholar_targets
                    .values()
                    .filter(|target| target.progress > 0.0),
            ) {
                *slot = ScholarTargetSnapshot {
                    active: true,
                    observed: target.visible,
                    pos: target.pos,
                    progress: target.progress,
                };
            }
            for (slot, number) in scholar_damage_numbers
                .iter_mut()
                .zip(self.scholar_damage_numbers.iter())
            {
                let age = (now - number.created_at).as_secs_f32();
                if age >= SCHOLAR_DAMAGE_NUMBER_SECONDS {
                    continue;
                }
                *slot = ScholarDamageNumberSnapshot {
                    active: true,
                    pos: number.pos,
                    amount: number.amount,
                    age,
                    seed: number.seed,
                };
            }
        }
        HudSnapshot {
            role: config.role,
            skill_layers,
            skill_ready: skill_ready_count > 0,
            skill_top_down,
            skill_count,
            wylder_skill_lock_active: config.role == Role::Wylder && self.wylder_skill_lock_active,
            wylder_skill_lock_has_target: config.role == Role::Wylder
                && self.wylder_skill_lock_has_target,
            wylder_skill_lock_pos: (config.role == Role::Wylder)
                .then_some(self.wylder_skill_lock_pos)
                .flatten(),
            wylder_skill_lock_scale: if config.role == Role::Wylder {
                self.wylder_skill_lock_scale
            } else {
                1.0
            },
            ironeye_precision_aiming: IRONEYE_MANUAL_AIMING.load(Ordering::Relaxed),
            standalone_precision_aiming: STANDALONE_PRECISION_AIMING.load(Ordering::Relaxed),
            precision_calibration_aiming: PRECISION_CALIBRATION_AIMING.load(Ordering::Relaxed),
            ironeye_weakness_marks,
            ironeye_weakness_bursts,
            recluse_elements: if config.role == Role::Recluse {
                self.recluse_elements
            } else {
                [None, None, None]
            },
            recluse_ready_magic: (config.role == Role::Recluse)
                .then_some(self.recluse_ready_magic)
                .flatten(),
            recluse_nearby_marks: if hud_visible && config.role == Role::Recluse {
                recluse_nearby_marks(world_chr_man, self.recluse_lock_damage_module)
            } else {
                [None; RECLUSE_MARK_MAX_TARGETS]
            },
            recluse_lock_element: (config.role == Role::Recluse)
                .then_some(self.recluse_lock_element)
                .flatten(),
            recluse_lock_pos: (config.role == Role::Recluse)
                .then_some(self.recluse_lock_pos)
                .flatten(),
            recluse_lock_debug_points: if config.role == Role::Recluse {
                self.recluse_lock_debug_points
            } else {
                [None; 5]
            },
            recluse_blood_debug: self.recluse_blood_debug,
            scholar_observing: config.role == Role::Scholar && self.scholar_observing,
            scholar_targets,
            scholar_damage_numbers,
            scholar_debug: if config.role == Role::Scholar {
                self.scholar_debug
            } else {
                ScholarScanDebug::default()
            },
            revenant_summons,
            revenant_skill_move_hud: config.role == Role::Revenant && self.revenant_skill_move_hud,
            revenant_effect_mask: if config.role == Role::Revenant {
                self.revenant_effect_mask
            } else {
                0
            },
            revenant_active_summon: if config.role == Role::Revenant {
                self.revenant_active_summon
            } else {
                None
            },
            revenant_buddy_count: if config.role == Role::Revenant {
                self.revenant_buddy_count
            } else {
                0
            },
            revenant_active_handle_container: if config.role == Role::Revenant {
                self.revenant_active_summon
                    .and_then(|index| self.revenant_summon_handles[index])
                    .map(|handle| handle.selector.container())
                    .unwrap_or(u32::MAX)
            } else {
                u32::MAX
            },
            revenant_active_handle_index: if config.role == Role::Revenant {
                self.revenant_active_summon
                    .and_then(|index| self.revenant_summon_handles[index])
                    .map(|handle| handle.selector.index())
                    .unwrap_or(u32::MAX)
            } else {
                u32::MAX
            },
            revenant_active_npc_id: if config.role == Role::Revenant {
                self.revenant_active_summon
                    .and_then(|index| self.revenant_summon_handles[index])
                    .and_then(|handle| world_chr_man.chr_ins_by_handle(&handle))
                    .map(|chr| chr.npc_id)
                    .unwrap_or(-1)
            } else {
                -1
            },
            undertaker_normal_skill_buff: config.role == Role::Undertaker
                && self.undertaker_buff_end.is_some()
                && self.undertaker_buff_duration < UNDERTAKER_ENHANCED_BUFF_SECONDS,
            undertaker_enhanced_skill_buff: config.role == Role::Undertaker
                && self.undertaker_buff_end.is_some()
                && self.undertaker_buff_duration >= UNDERTAKER_ENHANCED_BUFF_SECONDS,
            ultimate_progress: self.ultimate,
            ultimate_ready,
            ultimate_top_down,
            hud_solid: action_pressed,
            undertaker_free_ultimate_active,
            executor_ultimate_active: config.role == Role::Executor
                && self.executor_transform_end.is_some(),
        }
    }

    fn ultimate_ready(&self, config: &RoleConfig) -> bool {
        (config.role == Role::Undertaker && self.undertaker_free_ultimate_end.is_some())
            || (self.ultimate >= 1.0 && self.executor_transform_end.is_none())
    }

    fn undertaker_free_ultimate_active(&self, now: Instant) -> bool {
        self.undertaker_free_ultimate_end
            .is_some_and(|end| (end - now).as_secs_f32() > 0.0)
    }

    fn skill_ready_count(&self, config: &RoleConfig) -> usize {
        match config.skill_kind {
            SkillKind::NoCooldown => 1,
            SkillKind::UndertakerBuff if self.undertaker_buff_end.is_some() => 0,
            _ => self
                .skill_layers
                .iter()
                .take(config.skill_charges)
                .filter(|charge| **charge >= 1.0)
                .count(),
        }
    }
}

fn wylder_skill_lock_target(world_chr_man: &WorldChrMan) -> Option<WylderSkillLockTarget> {
    let Some(player) = world_chr_man.main_player.as_ref() else {
        return None;
    };
    // NR port: while the player is locked on, the camera cannot be swung onto the target, so the
    // locked enemy is the hookshot target (Transplantation feat-nr-nightfarers-to-er, 2026-11-17).
    wylder_skill_lock_locked_target(world_chr_man, player)
        .or_else(|| wylder_skill_lock_enemy_target_pos(world_chr_man, player))
        .or_else(|| wylder_skill_lock_wall_target_pos(player))
}

fn wylder_skill_lock_locked_target(
    world_chr_man: &WorldChrMan,
    player: &PlayerIns,
) -> Option<WylderSkillLockTarget> {
    let handle = player.locked_on_enemy;
    if handle.is_empty() {
        return None;
    }
    let chr = world_chr_man.chr_ins_by_handle(&handle)?;
    let player_pos = player.chr_ins.modules.as_ref().physics.as_ref().position;
    let target_pos = scholar_chr_physics_position(chr);
    let distance = distance_havok(player_pos, target_pos);
    if distance > WYLDER_SKILL_LOCK_MAX_DISTANCE {
        return None;
    }
    let screen_pos = hookshot_target_screen_pos(chr)?;
    Some(WylderSkillLockTarget {
        kind: WylderSkillLockTargetKind::Enemy(handle),
        screen_pos,
        world_pos: target_pos,
        distance,
    })
}

fn sync_precision_calibration_outputs(
    world_chr_man: &mut WorldChrMan,
    active_effects: &[i32],
) {
    let calibration_active = active_effects.contains(&SP_PRECISION_CALIBRATION);
    let has_target = calibration_active && precision_calibration_has_enemy_target(world_chr_man);
    let Some(player) = world_chr_man.main_player.as_mut() else {
        return;
    };

    if !calibration_active {
        // build.md B72: only remove what is there (this runs every frame)
        for sp in [SP_PRECISION_CALIBRATION_NO_TARGET, SP_PRECISION_CALIBRATION_TARGET] {
            if active_effects.contains(&sp) {
                player.chr_ins.remove_speffect(sp);
            }
        }
        return;
    }

    let desired = if has_target {
        SP_PRECISION_CALIBRATION_TARGET
    } else {
        SP_PRECISION_CALIBRATION_NO_TARGET
    };
    let undesired = if has_target {
        SP_PRECISION_CALIBRATION_NO_TARGET
    } else {
        SP_PRECISION_CALIBRATION_TARGET
    };

    if active_effects.contains(&undesired) {
        player.chr_ins.remove_speffect(undesired);
    }
    if !active_effects.contains(&desired) {
        player.apply_speffect(desired, true);
    }
}

fn precision_calibration_has_enemy_target(world_chr_man: &WorldChrMan) -> bool {
    let Some(player) = world_chr_man.main_player.as_ref() else {
        return false;
    };
    wylder_skill_lock_enemy_target_pos(world_chr_man, player).is_some()
}

fn wylder_skill_lock_enemy_target_pos(
    world_chr_man: &WorldChrMan,
    player: &PlayerIns,
) -> Option<WylderSkillLockTarget> {
    let player_pos = player.chr_ins.modules.as_ref().physics.as_ref().position;
    let mut scanned = 0usize;
    let mut best: Option<(WylderSkillLockTarget, f32)> = None;
    for entry in world_chr_man.chr_inses_by_distance().iter() {
        if scanned >= WYLDER_SKILL_LOCK_MAX_DISTANCE_ENTRIES {
            break;
        }
        scanned += 1;

        let chr = unsafe { entry.chr_ins.as_ref() };
        if scholar_reject_reason(chr).is_some() {
            continue;
        }
        let target_pos = scholar_chr_physics_position(chr);
        let target_distance = distance_havok(player_pos, target_pos);
        if target_distance > WYLDER_SKILL_LOCK_MAX_DISTANCE {
            continue;
        }
        let Some(screen_pos) = hookshot_target_screen_pos(chr) else {
            continue;
        };
        if !wylder_skill_lock_screen_pos_in_reticle(screen_pos) {
            continue;
        }
        if !scholar_has_line_of_sight(chr, player) {
            continue;
        }
        let score = wylder_skill_lock_screen_pos_score(screen_pos).unwrap_or(f32::MAX);
        if match best {
            Some((_, best_score)) => score < best_score,
            None => true,
        } {
            best = Some((
                WylderSkillLockTarget {
                    kind: WylderSkillLockTargetKind::Enemy(chr.field_ins_handle),
                    screen_pos,
                    world_pos: target_pos,
                    distance: target_distance,
                },
                score,
            ));
        }
    }
    best.map(|(target, _)| target)
}

fn wylder_skill_lock_wall_target_pos(player: &PlayerIns) -> Option<WylderSkillLockTarget> {
    let Ok(camera) = (unsafe { CSCamera::instance() }) else {
        return None;
    };
    let Ok(havok) = (unsafe { CSHavokMan::instance() }) else {
        return None;
    };
    let cam = camera.pers_cam_1.as_ref();
    let forward = cam.forward();
    let len = (forward.0 * forward.0 + forward.1 * forward.1 + forward.2 * forward.2).sqrt();
    if !len.is_finite() || len < 0.001 {
        return None;
    }

    let physics = player.chr_ins.modules.as_ref().physics.as_ref();
    let origin = HavokPosition(
        physics.position.0,
        physics.position.1 + (physics.hit_height * 0.62).clamp(0.8, 2.2),
        physics.position.2,
        0.0,
    );
    let distance = WYLDER_SKILL_LOCK_MAX_DISTANCE;
    let delta = PositionDelta(
        forward.0 / len * distance,
        forward.1 / len * distance,
        forward.2 / len * distance,
    );
    let mut best: Option<WylderSkillLockTarget> = None;
    for filter in WYLDER_SKILL_LOCK_WALL_FILTERS {
        let Some(hit) = havok
            .phys_world
            .as_ref()
            .cast_ray(filter, &origin, delta, player)
        else {
            continue;
        };
        let hit_distance = distance_havok(origin, hit);
        let hit_screen_pos = project_lock_on_position(
            fromsoftware_shared::F32Vector4(hit.0, hit.1, hit.2, 1.0),
            cam,
        );
        if hit_distance.is_finite()
            && hit_distance > WYLDER_SKILL_LOCK_MIN_WALL_HIT_DISTANCE
            && hit_distance <= WYLDER_SKILL_LOCK_MAX_DISTANCE
            && hit_screen_pos.is_some_and(wylder_skill_lock_screen_pos_in_reticle)
        {
            let screen_pos = hit_screen_pos.unwrap();
            if match best {
                Some(best) => hit_distance < best.distance,
                None => true,
            } {
                best = Some(WylderSkillLockTarget {
                    kind: WylderSkillLockTargetKind::Map,
                    screen_pos,
                    world_pos: hit,
                    distance: hit_distance,
                });
            }
        }
    }
    best
}

fn wylder_skill_lock_distance_scale(distance: f32) -> f32 {
    let t = ((distance - WYLDER_SKILL_LOCK_SCALE_NEAR_DISTANCE)
        / (WYLDER_SKILL_LOCK_MAX_DISTANCE - WYLDER_SKILL_LOCK_SCALE_NEAR_DISTANCE))
        .clamp(0.0, 1.0);
    lerp(WYLDER_SKILL_LOCK_SCALE_NEAR, WYLDER_SKILL_LOCK_SCALE_FAR, t)
}

fn wylder_skill_lock_screen_pos_in_reticle(pos: [f32; 2]) -> bool {
    wylder_skill_lock_screen_pos_score(pos).is_some_and(|score| {
        let Ok(window) = (unsafe { CSWindowImp::instance() }) else {
            return false;
        };
        let radius =
            (window.screen_height as f32).min(window.screen_width as f32)
                * WYLDER_SKILL_LOCK_SCREEN_RADIUS_FACTOR;
        score <= radius * radius
    })
}

fn wylder_skill_lock_screen_pos_score(pos: [f32; 2]) -> Option<f32> {
    let Ok(window) = (unsafe { CSWindowImp::instance() }) else {
        return None;
    };
    let width = window.screen_width as f32;
    let height = window.screen_height as f32;
    if width <= 0.0 || height <= 0.0 || !pos[0].is_finite() || !pos[1].is_finite() {
        return None;
    }
    let center = [width * 0.5, height * 0.5];
    Some(screen_distance_sq(pos, center))
}

fn role_config(role: Role) -> &'static RoleConfig {
    &ROLE_CONFIGS[role as usize]
}

fn active_role_from_effects(active_effects: &[i32]) -> Option<Role> {
    ROLE_CONFIGS
        .iter()
        .find(|config| active_effects.contains(&config.sp_effect))
        .map(|config| config.role)
}

const CAMERA_DIRECTED_MOVEMENT_EFFECT: i32 = 880951;
const CAMERA_DIRECTED_MIN_FRAME_DELTA: f32 = 0.001;
const CAMERA_DIRECTED_MAX_FRAME_DELTA: f32 = 0.25;
const CAMERA_DIRECTED_MAX_VERTICAL_DELTA: f32 = 0.045;
const CAMERA_DIRECTED_POSITION_DELTA_ENABLED: bool = false;

fn apply_camera_directed_position_delta_if_active() {
    if !CAMERA_DIRECTED_POSITION_DELTA_ENABLED {
        if let Ok(mut last) = CAMERA_DIRECTED_LAST_POSITION.lock() {
            *last = None;
        }
        return;
    }

    let Ok(world_chr_man) = (unsafe { WorldChrMan::instance_mut() }) else {
        return;
    };
    let Some(player) = world_chr_man.main_player.as_mut() else {
        return;
    };
    let current_position = player.chr_ins.modules.as_ref().physics.as_ref().position;
    if !chr_has_speffect(&player.chr_ins, CAMERA_DIRECTED_MOVEMENT_EFFECT) {
        if let Ok(mut last) = CAMERA_DIRECTED_LAST_POSITION.lock() {
            *last = None;
        }
        return;
    }

    let Some(camera_pitch) = camera_pitch_direction() else {
        return;
    };

    let Ok(mut last_position) = CAMERA_DIRECTED_LAST_POSITION.lock() else {
        return;
    };
    let Some(previous_position) = *last_position else {
        *last_position = Some(current_position);
        return;
    };

    let dx = current_position.0 - previous_position.0;
    let dy = current_position.1 - previous_position.1;
    let dz = current_position.2 - previous_position.2;
    let horizontal_len = (dx * dx + dz * dz).sqrt();
    if !current_position.0.is_finite()
        || !current_position.1.is_finite()
        || !current_position.2.is_finite()
        || !previous_position.0.is_finite()
        || !previous_position.1.is_finite()
        || !previous_position.2.is_finite()
        || !dy.is_finite()
        || !horizontal_len.is_finite()
        || horizontal_len < CAMERA_DIRECTED_MIN_FRAME_DELTA
        || horizontal_len > CAMERA_DIRECTED_MAX_FRAME_DELTA
        || dy.abs() > CAMERA_DIRECTED_MAX_FRAME_DELTA
    {
        *last_position = Some(current_position);
        return;
    }

    let vertical_delta =
        (camera_pitch * horizontal_len).clamp(-CAMERA_DIRECTED_MAX_VERTICAL_DELTA, CAMERA_DIRECTED_MAX_VERTICAL_DELTA);
    let redirected_position = HavokPosition(
        current_position.0,
        previous_position.1 + vertical_delta,
        current_position.2,
        current_position.3,
    );

    {
        let physics = player.chr_ins.modules.as_mut().physics.as_mut();
        physics.position = redirected_position;
        physics.chr_proxy_pos_update_requested = true;
        physics.standing_on_solid_ground = true;
        physics.touching_solid_ground = true;
    }
    player
        .chr_ins
        .chr_ctrl
        .as_mut()
        .chr_proxy_flags
        .set_position_sync_requested(true);

    *last_position = Some(redirected_position);
}

fn camera_pitch_direction() -> Option<f32> {
    let Ok(camera) = (unsafe { CSCamera::instance() }) else {
        return None;
    };
    let forward = camera.pers_cam_1.forward();
    let len = (forward.0 * forward.0 + forward.1 * forward.1 + forward.2 * forward.2).sqrt();
    if !len.is_finite() || len < 0.001 {
        return None;
    }
    Some((forward.1 / len).clamp(-1.0, 1.0))
}

const REVENANT_CONVERTED_SOUL_CHANCE_PERCENT: u32 = 15;
const REVENANT_CONVERTED_SOUL_LIMIT: usize = 10;
const REVENANT_CONVERTED_SOUL_SECONDS: f32 = 60.0;
const REVENANT_CONVERTED_SOUL_TEAM_TYPE: u8 = 47;
const REVENANT_CONVERTED_SOUL_SPEFFECT: i32 = 295000;
const REVENANT_CONVERTED_SOUL_APPEAR_ANIM_ID: i32 = 1830;
const REVENANT_CONVERTED_SOUL_DISAPPEAR_ANIM_ID: i32 = 1840;
const REVENANT_CONVERTED_SOUL_END_ANIM_SECONDS: f32 = 1.0;
const REVENANT_DEBUG_SPAWN_DELAY: Duration = Duration::from_millis(100);
const REVENANT_PASSIVE_BUDDY_ROUTE_ENABLED: bool = false;
const REVENANT_PASSIVE_INVALID_BUDDY_NPC_ID: i32 = -1;
const REVENANT_PASSIVE_BUDDY_PARAM_IDS: [u32; REVENANT_CONVERTED_SOUL_LIMIT] = [
    52950000, 52950001, 52950002, 52950003, 52950004, 52950005, 52950006, 52950007, 52950008,
    52950009,
];

#[derive(Clone, Copy)]
struct RevenantPassiveCandidate {
    handle: FieldInsHandle,
    npc_id: i32,
    npc_param_id: i32,
    npc_think_param_id: i32,
    position: HavokPosition,
}

fn revenant_passive_candidate(
    chr: &ChrIns,
    player_handle: FieldInsHandle,
) -> Option<RevenantPassiveCandidate> {
    if chr.field_ins_handle.is_empty()
        || chr.field_ins_handle == player_handle
        || chr.last_hit_by != player_handle
        || chr.team_type == REVENANT_CONVERTED_SOUL_TEAM_TYPE
        || chr.chr_type != ChrType::Npc
        || REVENANT_BUDDY_PARAM_IDS.contains(&(chr.npc_param_id as u32))
    {
        return None;
    }

    let data = chr.modules.as_ref().data.as_ref();
    if data.hp > 0 && !chr.chr_flags1c5.death_flag() {
        return None;
    }

    let npc_think_param_id = revenant_enemy_think_param(chr)?;
    if chr.npc_id <= 0
        || chr.npc_id == 1000
        || chr.npc_param_id <= 0
        || npc_think_param_id <= 0
    {
        return None;
    }

    Some(RevenantPassiveCandidate {
        handle: chr.field_ins_handle,
        npc_id: chr.npc_id,
        npc_param_id: chr.npc_param_id,
        npc_think_param_id,
        position: chr.modules.as_ref().physics.as_ref().position,
    })
}

fn revenant_enemy_think_param(chr: &ChrIns) -> Option<i32> {
    chr.as_subclass::<EnemyIns>()
        .map(runtime_enemy_npc_think_param)
        .filter(|think_param| *think_param > 0)
}

fn revenant_debug_spawn_submission_ready(
    creator_busy: bool,
    has_unbound_request: bool,
    now: Instant,
    ready_at: Instant,
) -> bool {
    !creator_busy && !has_unbound_request && now >= ready_at
}

fn revenant_creator_request_consumed(request_pending: bool, creator_busy: bool) -> bool {
    request_pending && !creator_busy
}

fn revenant_passive_candidate_validation(
    candidate: &RevenantPassiveCandidate,
) -> Result<(), &'static str> {
    if !(1..=9999).contains(&candidate.npc_id)
        || candidate.npc_param_id <= 0
        || candidate.npc_think_param_id <= 0
        || !candidate.position.0.is_finite()
        || !candidate.position.1.is_finite()
        || !candidate.position.2.is_finite()
    {
        return Err("invalid-fields");
    }

    let repository = unsafe { SoloParamRepository::instance() }.map_err(|_| "no-repository")?;
    if repository
        .get::<NpcParam>(candidate.npc_param_id as u32)
        .is_none()
    {
        return Err("missing-npc-param");
    }
    if repository
        .get::<NpcThinkParam>(candidate.npc_think_param_id as u32)
        .is_none()
    {
        return Err("missing-think-param");
    }
    Ok(())
}

fn revenant_converted_soul_should_disappear(chr: &ChrIns) -> bool {
    let data = chr.modules.as_ref().data.as_ref();
    revenant_soul_finished(data.hp, chr.chr_flags1c5.death_flag(), runtime_chr_character_disabled(chr))
}

fn revenant_soul_finished(hp: i32, death: bool, disabled: bool) -> bool {
    hp <= 0 || death || disabled
}

fn revenant_created_soul_matches(soul: &RevenantDebugSoul, chr: &ChrIns) -> bool {
    chr as *const ChrIns as usize != soul.creator_previous
        && chr.npc_id == soul.npc_id && chr.npc_param_id == soul.npc_param_id
}

fn revenant_passive_roll(handle: FieldInsHandle, now: Instant) -> bool {
    let mut value = handle.selector.0 as u64
        ^ ((handle.block_id.area() as u64) << 32)
        ^ ((handle.block_id.block() as u64) << 40)
        ^ (now.elapsed().as_nanos() as u64);
    value ^= value >> 33;
    value = value.wrapping_mul(0xff51afd7ed558ccd);
    value ^= value >> 33;
    value = value.wrapping_mul(0xc4ceb9fe1a85ec53);
    value ^= value >> 33;
    (value % 100) < REVENANT_CONVERTED_SOUL_CHANCE_PERCENT as u64
}

fn reserve_revenant_passive_buddy_slot(
    npc_param_id: i32,
    npc_think_param_id: i32,
    active_souls: &HashMap<u32, RevenantConvertedSoul>,
) -> Option<(u32, i32)> {
    let Ok(param_repository) = (unsafe { SoloParamRepository::instance_mut() }) else {
        return None;
    };

    for buddy_param_id in REVENANT_PASSIVE_BUDDY_PARAM_IDS {
        if active_souls.contains_key(&buddy_param_id) {
            continue;
        }

        let Some(row) = param_repository.get_mut::<BuddyParam>(buddy_param_id) else {
            continue;
        };
        let trigger_effect = row.trigger_sp_effect_id();
        if trigger_effect <= 0 {
            continue;
        }

        row.set_npc_param_id(npc_param_id);
        row.set_npc_think_param_id(npc_think_param_id);
        row.set_npc_param_id_ridden(REVENANT_PASSIVE_INVALID_BUDDY_NPC_ID);
        row.set_npc_think_param_id_ridden(REVENANT_PASSIVE_INVALID_BUDDY_NPC_ID);
        return Some((buddy_param_id, trigger_effect));
    }

    None
}

fn request_revenant_passive_summon(world_chr_man: &mut WorldChrMan, trigger_effect: i32) {
    world_chr_man
        .summon_buddy_manager
        .item_use_cooldown_timer = 0.0;
    world_chr_man
        .summon_buddy_manager
        .request_summon_speffect_id = trigger_effect;

    if let Some(player) = world_chr_man.main_player.as_deref_mut() {
        player.apply_speffect(trigger_effect, true);
    }
}

fn prepare_revenant_passive_buddy(chr: &mut ChrIns) {
    if !chr_has_speffect(chr, REVENANT_CONVERTED_SOUL_SPEFFECT) {
        chr.apply_speffect(REVENANT_CONVERTED_SOUL_SPEFFECT, true);
    }

    chr.team_type = REVENANT_CONVERTED_SOUL_TEAM_TYPE;
    chr.last_hit_by = FieldInsHandle::none();
    chr.load_state.set_extinction_death(false);
    chr.chr_flags1c4.set_is_render_group_enabled(true);
    chr.chr_flags1c5.set_death_flag(false);
    chr.chr_flags1c5.set_enable_render(true);
    chr.chr_flags1c8.set_is_active(true);
    chr.chr_activation_flags.set_activation_enabled(true);
    update_runtime_chr_debug_flags(
        chr,
        CHR_DEBUG_FORCE_LOADED,
        CHR_DEBUG_FORCE_UNLOADED
            | CHR_DEBUG_CHARACTER_DISABLED
            | CHR_DEBUG_DISABLED_UPDATES
            | CHR_DEBUG_DISABLED_HIT
            | CHR_DEBUG_DISABLED_MOVEMENT
            | CHR_DEBUG_DISABLED_SECONDARY_ACTIONS,
    );
    chr.opacity_keyframes_multiplier = 1.0;
    chr.opacity_keyframes_multiplier_previous = 1.0;
    chr.tint_alpha_multiplier = 1.0;
    chr.tint_alpha_multiplier_modifier = 1.0;
    chr.camouflage_transparency = 1.0;
    chr.base_transparency = 1.0;
    chr.base_transparency_modifier = 1.0;

    let data = chr.modules.as_mut().data.as_mut();
    let max_hp = data.max_hp.max(1);
    if data.hp <= 0 {
        data.hp = max_hp;
    }
}

fn prepare_revenant_debug_soul(chr: &mut ChrIns) {
    prepare_revenant_passive_buddy(chr);
    chr.modules
        .action_flag
        .action_modifiers_flags
        .set_disable_floating_gauge_display(false);
}

fn request_revenant_debug_soul_animation(chr: &mut ChrIns, anim_id: i32) {
    chr.modules.as_mut().event.as_mut().request_animation_id = anim_id;
}

fn release_revenant_debug_soul(world_chr_man: &mut WorldChrMan, soul: &RevenantDebugSoul) {
    let Some(handle) = soul.handle else {
        // Role changes/timeouts can race creation. Retain the request until its
        // result can be bound and retired, independently of the new role.
        revenant_cleanup::stage_unbound(*soul);
        return;
    };
    let Some(chr) = revenant_debug_chr_by_handle_mut(world_chr_man, handle) else {
        return;
    };
    if soul.character != chr as *mut ChrIns as usize {
        return;
    }

    let data = chr.modules.as_mut().data.as_mut();
    data.hp = 0;
    chr.chr_flags1c5.set_death_flag(true);
    chr.chr_flags1c5.set_enable_render(false);
    chr.chr_flags1c8.set_is_active(false);
    update_runtime_chr_debug_flags(
        chr,
        CHR_DEBUG_FORCE_UNLOADED
            | CHR_DEBUG_CHARACTER_DISABLED
            | CHR_DEBUG_DISABLED_UPDATES
            | CHR_DEBUG_DISABLED_HIT
            | CHR_DEBUG_DISABLED_MOVEMENT
            | CHR_DEBUG_DISABLED_SECONDARY_ACTIONS,
        CHR_DEBUG_FORCE_LOADED,
    );
    chr.base_transparency = 0.0;
    chr.base_transparency_modifier = 0.0;
    chr.tint_alpha_multiplier = 0.0;
    chr.tint_alpha_multiplier_modifier = 0.0;
    let character = chr as *mut ChrIns as usize;
    revenant_cleanup::stage(world_chr_man, handle, character);
}

fn release_revenant_passive_soul(world_chr_man: &mut WorldChrMan, soul: &RevenantConvertedSoul) {
    clear_revenant_passive_buddy_slot(soul.buddy_param_id);

    if let Some(group) = revenant_buddy_group_by_param_id_mut(world_chr_man, soul.buddy_param_id) {
        let data = group.chr.modules.as_mut().data.as_mut();
        data.hp = 0;
        group.chr.chr_flags1c5.set_death_flag(true);
        group.chr.chr_flags1c5.set_enable_render(false);
        group.chr.chr_flags1c8.set_is_active(false);
        update_runtime_chr_debug_flags(
            group.chr,
            CHR_DEBUG_FORCE_UNLOADED | CHR_DEBUG_CHARACTER_DISABLED | CHR_DEBUG_DISABLED_UPDATES,
            CHR_DEBUG_FORCE_LOADED,
        );
    } else if let Some(handle) = soul.handle {
        if let Some(chr) = revenant_buddy_chr_by_handle_mut(world_chr_man, handle) {
            let data = chr.modules.as_mut().data.as_mut();
            data.hp = 0;
            chr.chr_flags1c5.set_death_flag(true);
            chr.chr_flags1c5.set_enable_render(false);
            chr.chr_flags1c8.set_is_active(false);
            update_runtime_chr_debug_flags(
                chr,
                CHR_DEBUG_FORCE_UNLOADED
                    | CHR_DEBUG_CHARACTER_DISABLED
                    | CHR_DEBUG_DISABLED_UPDATES,
                CHR_DEBUG_FORCE_LOADED,
            );
        }
    }
}

fn clear_revenant_passive_buddy_slot(buddy_param_id: u32) {
    let Ok(param_repository) = (unsafe { SoloParamRepository::instance_mut() }) else {
        return;
    };
    let Some(row) = param_repository.get_mut::<BuddyParam>(buddy_param_id) else {
        return;
    };
    row.set_npc_param_id(REVENANT_PASSIVE_INVALID_BUDDY_NPC_ID);
    row.set_npc_think_param_id(REVENANT_PASSIVE_INVALID_BUDDY_NPC_ID);
    row.set_npc_param_id_ridden(REVENANT_PASSIVE_INVALID_BUDDY_NPC_ID);
    row.set_npc_think_param_id_ridden(REVENANT_PASSIVE_INVALID_BUDDY_NPC_ID);
}

fn hide_revenant_native_summon_hud_if_revenant() {
    let Ok(world_chr_man) = (unsafe { WorldChrMan::instance_mut() }) else {
        return;
    };
    let active_effects = {
        let Some(player) = world_chr_man.main_player.as_ref() else {
            return;
        };
        player
            .chr_ins
            .special_effect
            .entries()
            .map(|entry| entry.param_id)
            .collect::<Vec<_>>()
    };
    if active_role_from_effects(&active_effects) != Some(Role::Revenant) {
        return;
    }

    let revenant_buddy_handles = revenant_split_foreign_buddies(world_chr_man).0;
    suppress_revenant_buddy_floating_gauges(world_chr_man);
    hide_revenant_native_summon_hud(&revenant_buddy_handles);
}

fn suppress_revenant_buddy_floating_gauges(world_chr_man: &mut WorldChrMan) {
    for group in world_chr_man
        .summon_buddy_manager
        .groups
        .iter()
        .flat_map(|entry| entry.second.iter())
    {
        if !REVENANT_BUDDY_PARAM_IDS.contains(&(group.buddy_param_id as u32)) {
            continue;
        }

        let chr = unsafe { &mut *group.chr_ins.as_ptr() };
        if chr.field_ins_handle.is_empty() {
            continue;
        }

        chr.modules
            .action_flag
            .action_modifiers_flags
            .set_disable_floating_gauge_display(true);
    }
}

fn hide_revenant_native_summon_hud(revenant_buddy_handles: &[FieldInsHandle]) {
    let Ok(fe_man) = (unsafe { CSFeManImp::instance_mut() }) else {
        return;
    };

    hide_revenant_summon_msg(&mut fe_man.summon_msg_queue.current);
    for entry in &mut fe_man.summon_msg_queue.list.data {
        hide_revenant_summon_msg(&mut entry.data);
    }
    hide_revenant_summon_msg(&mut fe_man.summon_msg_queue.list.head.data);
    fe_man.frontend_values.summoned_spirit_ash_count = 0;
    for display in &mut fe_man.frontend_values.spirit_ash_display {
        display.suppress();
    }
    for display in &mut fe_man.friendly_chr_tag_displays {
        if revenant_friend_tag_should_hide(
            display.field_ins_handle,
            display.role_name_color,
            display.is_down_scaled,
            display.is_debug_summon,
            revenant_buddy_handles,
        ) {
            display.is_visible = false;
            display.is_not_on_screen = false;
            display.field_ins_handle = FieldInsHandle::none();
            display.hp = 0;
            display.max_recoverable_hp = 0;
            display.max_hp = 0;
            display.hp_max_uncapped = 0;
            display.last_damage_time_delta = 999.0;
        }
    }

    let front_end_values = unsafe { fe_man.front_end_view.front_end_view_values.as_mut() };
    front_end_values.summoned_spirit_ash_count = 0;
    for display in &mut front_end_values.spirit_ash_display {
        display.suppress();
    }
    for display in &mut fe_man.frontend_values.friendly_chr_tag_data {
        hide_revenant_frontend_tag(display, revenant_buddy_handles);
    }
    for display in &mut front_end_values.friendly_chr_tag_data {
        hide_revenant_frontend_tag(display, revenant_buddy_handles);
    }
}

fn hide_revenant_frontend_tag(display: &mut eldenring::cs::TagHudData, handles: &[FieldInsHandle]) {
    if !revenant_friend_tag_should_hide(
        display.field_ins_handle,
        display.role_name_color,
        display.is_down_scaled,
        false,
        handles,
    ) {
        return;
    }

    display.is_visible = false;
    display.update_position = false;
    display.is_not_on_screen = false;
    display.field_ins_handle = FieldInsHandle::none();
    display.hp = 0;
    display.hp_max_uncapped_difference = 0;
    display.hp_max_uncapped = 0;
    display.last_damage_taken = 0;
    display.last_hp_value = 0;
}

fn revenant_friend_tag_should_hide(
    handle: FieldInsHandle,
    role_name_color: u8,
    is_down_scaled: bool,
    _is_debug_summon: bool,
    handles: &[FieldInsHandle],
) -> bool {
    // B69 (co-op): in a session other players' tags share these flags, so only the Revenant's own summons are hidden.
    handles.iter().any(|known| *known == handle)
        || (!coop_in_session() && (role_name_color == 1 || is_down_scaled))
}

fn hide_revenant_summon_msg(message: &mut eldenring::cs::SummonMsgData) {
    message.suppress();
}

fn revenant_alive_buddy_handles(world_chr_man: &WorldChrMan) -> Vec<FieldInsHandle> {
    let mut handles = revenant_buddy_group_handles(world_chr_man);
    for handle in world_chr_man
        .summon_buddy_chr_set
        .characters()
        .filter(|chr| revenant_buddy_hp_ratio(chr).is_some())
        .map(|chr| chr.field_ins_handle)
    {
        if !handles.iter().any(|known| known == &handle) {
            handles.push(handle);
        }
    }
    handles
}

fn revenant_buddy_group_handles(world_chr_man: &WorldChrMan) -> Vec<FieldInsHandle> {
    world_chr_man
        .summon_buddy_manager
        .groups
        .iter()
        .flat_map(|entry| entry.second.iter())
        .filter_map(|group| {
            let chr = unsafe { group.chr_ins.as_ref() };
            if chr.field_ins_handle.is_empty() {
                None
            } else {
                Some(chr.field_ins_handle)
            }
        })
        .collect()
}

fn revenant_buddy_hp_ratio_by_slot(
    world_chr_man: &WorldChrMan,
    index: usize,
    handle: Option<FieldInsHandle>,
) -> Option<f32> {
    revenant_buddy_chr_by_param_id(world_chr_man, REVENANT_BUDDY_PARAM_IDS[index])
        .and_then(revenant_buddy_hp_ratio)
        .or_else(|| handle.and_then(|handle| revenant_buddy_hp_ratio_by_handle(world_chr_man, handle)))
}

fn revenant_buddy_chr_by_param_id(
    world_chr_man: &WorldChrMan,
    buddy_param_id: u32,
) -> Option<&ChrIns> {
    world_chr_man
        .summon_buddy_manager
        .groups
        .iter()
        .flat_map(|entry| entry.second.iter())
        .find_map(|group| {
            if group.buddy_param_id != buddy_param_id as i32 {
                return None;
            }
            let chr = unsafe { group.chr_ins.as_ref() };
            if chr.field_ins_handle.is_empty() {
                None
            } else {
                Some(chr)
            }
        })
}

struct RevenantBuddyGroupChrMut<'a> {
    chr: &'a mut ChrIns,
    disappear_requested: bool,
}

fn revenant_buddy_group_by_param_id_mut(
    world_chr_man: &mut WorldChrMan,
    buddy_param_id: u32,
) -> Option<RevenantBuddyGroupChrMut<'_>> {
    world_chr_man
        .summon_buddy_manager
        .groups
        .iter()
        .flat_map(|entry| entry.second.iter())
        .find_map(|group| {
            if group.buddy_param_id != buddy_param_id as i32 {
                return None;
            }
            let chr = unsafe { &mut *group.chr_ins.as_ptr() };
            if chr.field_ins_handle.is_empty() {
                None
            } else {
                Some(RevenantBuddyGroupChrMut {
                    chr,
                    disappear_requested: group.disappear_requested,
                })
            }
        })
}

fn revenant_buddy_chr_by_handle_mut(
    world_chr_man: &mut WorldChrMan,
    handle: FieldInsHandle,
) -> Option<&mut ChrIns> {
    let chr_ptr = world_chr_man
        .summon_buddy_chr_set
        .chr_ins_by_handle_mut(&handle)
        .map(|chr| chr as *mut ChrIns)
        .or_else(|| {
            world_chr_man
                .chr_ins_by_handle_mut(&handle)
                .map(|chr| chr as *mut ChrIns)
        })?;
    Some(unsafe { &mut *chr_ptr })
}

fn revenant_buddy_chr_by_handle(
    world_chr_man: &WorldChrMan,
    handle: FieldInsHandle,
) -> Option<&ChrIns> {
    world_chr_man
        .summon_buddy_chr_set
        .chr_ins_by_handle(&handle)
        .or_else(|| world_chr_man.chr_ins_by_handle(&handle))
}

fn revenant_debug_chr_by_handle_mut(
    world_chr_man: &mut WorldChrMan,
    handle: FieldInsHandle,
) -> Option<&mut ChrIns> {
    let chr_ptr = world_chr_man
        .debug_chr_set
        .chr_ins_by_handle_mut(&handle)
        .map(|chr| chr as *mut ChrIns)
        .or_else(|| {
            world_chr_man
                .chr_ins_by_handle_mut(&handle)
                .map(|chr| chr as *mut ChrIns)
        })?;
    Some(unsafe { &mut *chr_ptr })
}

fn revenant_debug_chr_by_handle(
    world_chr_man: &WorldChrMan,
    handle: FieldInsHandle,
) -> Option<&ChrIns> {
    world_chr_man
        .debug_chr_set
        .chr_ins_by_handle(&handle)
        .or_else(|| world_chr_man.chr_ins_by_handle(&handle))
}

fn apply_revenant_buddy_hp_ratio(chr: &mut ChrIns, hp_ratio: f32) {
    let data = chr.modules.as_mut().data.as_mut();
    let max_hp = data.max_hp.max(1);
    data.hp = ((max_hp as f32) * hp_ratio.clamp(0.0, 1.0))
        .round()
        .clamp(0.0, max_hp as f32) as i32;
}

fn revenant_buddy_param_npc_ids() -> [Option<i32>; REVENANT_SUMMON_COUNT] {
    let Ok(param_repository) = (unsafe { SoloParamRepository::instance() }) else {
        return [None; REVENANT_SUMMON_COUNT];
    };

    let mut npc_ids = [None; REVENANT_SUMMON_COUNT];
    for (index, param_id) in REVENANT_BUDDY_PARAM_IDS.into_iter().enumerate() {
        npc_ids[index] = param_repository
            .get::<BuddyParam>(param_id)
            .map(|row| row.npc_param_id())
            .filter(|npc_id| *npc_id > 0);
    }
    npc_ids
}

fn revenant_find_new_buddy_handle(
    world_chr_man: &WorldChrMan,
    target_npc_id: Option<i32>,
    current_handles: &[FieldInsHandle],
    baseline: &[FieldInsHandle],
    handles: &[Option<FieldInsHandle>; REVENANT_SUMMON_COUNT],
) -> Option<FieldInsHandle> {
    if let Some(handle) =
        revenant_find_matching_buddy_handle(world_chr_man, current_handles, target_npc_id, handles)
    {
        return Some(handle);
    }

    current_handles
        .iter()
        .copied()
        .find(|handle| {
            !baseline.iter().any(|known| known == handle)
                && !handles.iter().flatten().any(|known| known == handle)
        })
        .or_else(|| {
            revenant_find_untracked_buddy_handle(world_chr_man, target_npc_id, current_handles, handles)
        })
}

fn revenant_find_untracked_buddy_handle(
    world_chr_man: &WorldChrMan,
    target_npc_id: Option<i32>,
    current_handles: &[FieldInsHandle],
    handles: &[Option<FieldInsHandle>; REVENANT_SUMMON_COUNT],
) -> Option<FieldInsHandle> {
    if let Some(handle) =
        revenant_find_matching_buddy_handle(world_chr_man, current_handles, target_npc_id, handles)
    {
        return Some(handle);
    }

    current_handles
        .iter()
        .copied()
        .find(|handle| !handles.iter().flatten().any(|known| known == handle))
        .or_else(|| current_handles.first().copied())
}

fn revenant_find_matching_buddy_handle(
    world_chr_man: &WorldChrMan,
    current_handles: &[FieldInsHandle],
    target_npc_id: Option<i32>,
    handles: &[Option<FieldInsHandle>; REVENANT_SUMMON_COUNT],
) -> Option<FieldInsHandle> {
    let target_npc_id = target_npc_id?;
    current_handles
        .iter()
        .copied()
        .find(|handle| {
            !handles.iter().flatten().any(|known| known == handle)
                && world_chr_man
                    .summon_buddy_chr_set
                    .chr_ins_by_handle(&handle)
                    .or_else(|| world_chr_man.chr_ins_by_handle(&handle))
                    .is_some_and(|chr| chr.npc_id == target_npc_id)
        })
}

fn revenant_buddy_hp_ratio_by_handle(
    world_chr_man: &WorldChrMan,
    handle: FieldInsHandle,
) -> Option<f32> {
    revenant_buddy_hp_ratio_from_fe(handle).or_else(|| {
        world_chr_man
            .summon_buddy_chr_set
            .chr_ins_by_handle(&handle)
            .and_then(revenant_buddy_hp_ratio)
            .or_else(|| world_chr_man.chr_ins_by_handle(&handle).and_then(revenant_buddy_hp_ratio))
    })
}

fn revenant_active_effect_index(
    active_index: Option<usize>,
    pending_index: Option<usize>,
    hp_ratio: Option<f32>,
) -> Option<usize> {
    let index = active_index.filter(|index| *index < REVENANT_SUMMON_COUNT)?;
    if pending_index == Some(index) || hp_ratio? <= 0.0 {
        return None;
    }
    Some(index)
}

fn revenant_buddy_hp_ratio_from_fe(handle: FieldInsHandle) -> Option<f32> {
    if handle.is_empty() {
        return None;
    }

    let fe_man = unsafe { CSFeManImp::instance() }.ok()?;
    for display in &fe_man.frontend_values.spirit_ash_display {
        if display.field_ins_handle == handle {
            return hp_ratio_from_u32(display.hp, display.hp_max_uncapped);
        }
    }

    for display in &fe_man.friendly_chr_tag_displays {
        if display.field_ins_handle == handle {
            return hp_ratio_from_u32(display.hp, display.max_hp.max(display.hp_max_uncapped));
        }
    }

    fe_man
        .frontend_values
        .friendly_chr_tag_data
        .iter()
        .find(|display| display.field_ins_handle == handle)
        .and_then(|display| hp_ratio_from_u32(display.hp, display.hp_max_uncapped))
}

fn hp_ratio_from_u32(hp: u32, max_hp: u32) -> Option<f32> {
    if max_hp == 0 {
        return None;
    }
    Some((hp as f32 / max_hp as f32).clamp(0.0, 1.0))
}

fn collect_resurrection_accumulation_teammate_snapshots(
    snapshots: &mut Vec<TeammateResurrectionAccumulationSnapshot>,
    world_chr_man: &WorldChrMan,
    player_handle: FieldInsHandle,
    player_team_type: u8,
    player_position: HavokPosition,
) {
    snapshots.extend(world_chr_man.player_chr_set.characters().filter_map(|candidate| {
            let chr = &candidate.chr_ins;
            let friendly = resurrection_accumulation_teammate_is_friendly(
                chr.chr_type,
                chr.team_type,
                player_team_type,
            );
            let runtime_visible = !runtime_chr_force_unloaded(chr)
                && !runtime_chr_character_disabled(chr)
                && !chr.load_state.backread_disabled();
            if !resurrection_accumulation_teammate_should_display(
                chr.field_ins_handle.is_empty(),
                chr.field_ins_handle == player_handle,
                friendly,
                runtime_visible,
                chr_has_speffect(chr, SP_RESURRECTION_ACCUMULATION_HUD),
            ) {
                return None;
            }

            let super_armor = chr.modules.as_ref().super_armor.as_ref();
            let screen_pos =
                resurrection_accumulation_teammate_screen_pos(player_position, chr)?;
            Some(TeammateResurrectionAccumulationSnapshot {
                progress: normalized_super_armor(
                    super_armor.sa_durability,
                    super_armor.sa_durability_max,
                ),
                screen_pos,
            })
        }))
}

fn resurrection_accumulation_teammate_is_friendly(
    chr_type: ChrType,
    candidate_team_type: u8,
    player_team_type: u8,
) -> bool {
    if matches!(
        chr_type,
        ChrType::None
            | ChrType::Duelist
            | ChrType::Ghost
            | ChrType::Ghost1
            | ChrType::Npc
            | ChrType::BloodstainGhost
            | ChrType::BonfireGhost
            | ChrType::MessageGhost
            | ChrType::BloodyFinger
            | ChrType::Recusant
            | ChrType::FesteringBloodyFinger
            | ChrType::WhiteSummonNpc
            | ChrType::BloodyFingerNpc
            | ChrType::RecusantNpc
    ) {
        return false;
    }

    matches!(
        chr_type,
        ChrType::Local | ChrType::WhitePhantom | ChrType::BluePhantom
    ) || (player_team_type != 0 && candidate_team_type == player_team_type)
}

fn resurrection_accumulation_teammate_should_display(
    empty_handle: bool,
    local_player: bool,
    friendly: bool,
    runtime_visible: bool,
    has_activation_effect: bool,
) -> bool {
    !empty_handle && !local_player && friendly && runtime_visible && has_activation_effect
}

fn normalized_super_armor(current: f32, maximum: f32) -> f32 {
    if !current.is_finite() || !maximum.is_finite() || maximum <= 0.0 {
        return 0.0;
    }
    (current / maximum).clamp(0.0, 1.0)
}

fn revenant_buddy_hp_ratio(chr: &ChrIns) -> Option<f32> {
    if chr.field_ins_handle.is_empty() {
        return None;
    }
    revenant_buddy_hp_ratio_from_fe(chr.field_ins_handle).or_else(|| {
        let data = chr.modules.as_ref().data.as_ref();
        if data.max_hp <= 0 || data.hp < 0 {
            return None;
        }
        Some((data.hp as f32 / data.max_hp as f32).clamp(0.0, 1.0))
    })
}

fn collect_scholar_links(
    world_chr_man: &WorldChrMan,
    config: &RoleConfig,
    active_effects: &[i32],
) -> Vec<ScholarLink> {
    let mut links = Vec::new();
    if let Some(player) = world_chr_man.main_player.as_ref() {
        if active_effects.contains(&config.effect(SP_SCHOLAR_SYMPATHY_SELF)) {
            push_scholar_link(&mut links, &player.chr_ins, ScholarLinkKind::SelfLink);
        }
    }

    for entry in world_chr_man.chr_inses_by_distance().iter() {
        let chr = unsafe { entry.chr_ins.as_ref() };
        if chr_data_hp(chr) <= 0 {
            continue;
        }
        let kind = if chr_has_speffect(chr, config.effect(SP_SCHOLAR_SYMPATHY_ENEMY)) {
            ScholarLinkKind::Enemy
        } else if chr_has_speffect(chr, config.effect(SP_SCHOLAR_SYMPATHY_ALLY)) {
            ScholarLinkKind::Ally
        } else if chr_has_speffect(chr, config.effect(SP_SCHOLAR_SYMPATHY_SELF)) {
            ScholarLinkKind::SelfLink
        } else {
            continue;
        };
        push_scholar_link(&mut links, chr, kind);
    }

    links
}

fn push_scholar_link(links: &mut Vec<ScholarLink>, chr: &ChrIns, kind: ScholarLinkKind) {
    if links.iter().any(|link| link.handle == chr.field_ins_handle) {
        return;
    }
    links.push(ScholarLink {
        handle: chr.field_ins_handle,
        kind,
        hp: chr_data_hp(chr),
        last_hit_by: (!chr.last_hit_by.is_empty()).then_some(chr.last_hit_by),
    });
}

fn scholar_link_is_friendly(link: &ScholarLink) -> bool {
    matches!(link.kind, ScholarLinkKind::SelfLink | ScholarLinkKind::Ally)
}

fn scholar_counter_attacker(
    world_chr_man: &WorldChrMan,
    links: &[ScholarLink],
    victim: FieldInsHandle,
    last_hit_by: Option<FieldInsHandle>,
    locked_on_enemy: Option<FieldInsHandle>,
) -> Option<FieldInsHandle> {
    if let Some(attacker) = last_hit_by {
        if scholar_linked_enemy(links, attacker) {
            return Some(attacker);
        }
    }
    if let Some(locked_on_enemy) = locked_on_enemy {
        if scholar_linked_enemy(links, locked_on_enemy) {
            return Some(locked_on_enemy);
        }
    }
    if let Some(nearest) = scholar_nearest_linked_enemy(world_chr_man, links, victim) {
        return Some(nearest);
    }

    let mut enemies = links
        .iter()
        .filter(|link| link.kind == ScholarLinkKind::Enemy)
        .map(|link| link.handle);
    let only_enemy = enemies.next()?;
    enemies.next().is_none().then_some(only_enemy)
}

fn scholar_nearest_linked_enemy(
    world_chr_man: &WorldChrMan,
    links: &[ScholarLink],
    victim: FieldInsHandle,
) -> Option<FieldInsHandle> {
    let victim_pos = scholar_chr_position_by_handle(world_chr_man, victim)?;
    links
        .iter()
        .filter(|link| link.kind == ScholarLinkKind::Enemy)
        .filter_map(|link| {
            let pos = scholar_chr_position_by_handle(world_chr_man, link.handle)?;
            Some((link.handle, distance3(victim_pos, pos)))
        })
        .min_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(handle, _)| handle)
}

fn scholar_chr_position_by_handle(
    world_chr_man: &WorldChrMan,
    handle: FieldInsHandle,
) -> Option<fromsoftware_shared::F32Vector4> {
    if let Some(player) = world_chr_man.main_player.as_ref() {
        if player.chr_ins.field_ins_handle == handle {
            return Some(player.chr_ins.chr_ctrl.as_ref().model_matrix.3);
        }
    }
    world_chr_man
        .chr_ins_by_handle(&handle)
        .map(|chr| chr.chr_ctrl.as_ref().model_matrix.3)
}

fn scholar_linked_enemy(links: &[ScholarLink], handle: FieldInsHandle) -> bool {
    links
        .iter()
        .any(|link| link.kind == ScholarLinkKind::Enemy && link.handle == handle)
}

fn scholar_scaled_amount(amount: i32, rate: f32) -> i32 {
    ((amount.max(0) as f32) * rate).floor() as i32
}

fn chr_has_speffect(chr: &ChrIns, sp_effect: i32) -> bool {
    chr.special_effect
        .entries()
        .any(|entry| entry.param_id == sp_effect)
}

fn wylder_hookshot_target_result(
    world_chr_man: &WorldChrMan,
) -> Option<(FieldInsHandle, WylderHookshotNativeResult)> {
    for entry in world_chr_man.chr_inses_by_distance().iter() {
        let chr = unsafe { entry.chr_ins.as_ref() };
        let result = if chr_has_speffect(chr, SP_WYLDER_HOOKSHOT_IMPACT_ACCEPTED) {
            WylderHookshotNativeResult::PullEnemy
        } else if chr_has_speffect(chr, SP_WYLDER_HOOKSHOT_IMPACT_REJECTED) {
            WylderHookshotNativeResult::PullToEnemy
        } else {
            continue;
        };
        return Some((chr.field_ins_handle, result));
    }
    None
}

fn wylder_hookshot_destination_sample(
    world_chr_man: &WorldChrMan,
    destination: WylderHookshotMovementDestination,
) -> Option<(HavokPosition, Option<WylderHookshotCapsule>)> {
    match destination {
        WylderHookshotMovementDestination::Enemy(handle) => world_chr_man
            .chr_ins_by_handle(&handle)
            .map(|target| {
                (
                    scholar_chr_physics_position(target),
                    wylder_hookshot_chr_capsule(target),
                )
            }),
        WylderHookshotMovementDestination::Point(position) => Some((position, None)),
    }
}

fn clear_wylder_hookshot_player_outputs(world_chr_man: &mut WorldChrMan) {
    let Some(player) = world_chr_man.main_player.as_mut() else {
        return;
    };
    for output in [
        SP_WYLDER_HOOKSHOT_PULL_ENEMY,
        SP_WYLDER_HOOKSHOT_PULL_TO_ENEMY,
        SP_WYLDER_HOOKSHOT_PULL_TO_MAP,
    ] {
        player.chr_ins.remove_speffect(output);
    }
}

fn chr_data_hp(chr: &ChrIns) -> i32 {
    chr.modules.as_ref().data.as_ref().hp
}

fn duchess_replay_snapshot(chr: &ChrIns) -> DuchessReplaySnapshot {
    DuchessReplaySnapshot {
        hp: chr_data_hp(chr),
        status: duchess_resist_values(chr),
        super_armor: chr.modules.as_ref().super_armor.as_ref().sa_durability,
    }
}

fn duchess_resist_values(chr: &ChrIns) -> [i32; 7] {
    let chr_ptr = chr as *const _ as usize;
    let module_bag = unsafe { *((chr_ptr + CHR_MODULE_BAG_OFFSET) as *const usize) };
    if module_bag == 0 {
        return [0; 7];
    }
    let resist_module = unsafe { *((module_bag + MODULE_RESIST_OFFSET) as *const usize) };
    if resist_module == 0 {
        return [0; 7];
    }

    let mut values = [0; 7];
    for (index, slot) in values.iter_mut().enumerate() {
        let value = unsafe { *((resist_module + 0x10 + index * 4) as *const i32) };
        *slot = if (0..1_000_000).contains(&value) {
            value
        } else {
            0
        };
    }
    values
}

fn hp_by_handle(world_chr_man: &WorldChrMan, handle: FieldInsHandle) -> Option<i32> {
    if let Some(player) = world_chr_man.main_player.as_ref() {
        if player.chr_ins.field_ins_handle == handle {
            return Some(chr_data_hp(&player.chr_ins));
        }
    }
    world_chr_man.chr_ins_by_handle(&handle).map(chr_data_hp)
}

fn apply_scholar_sympathy_damage_speffect(
    world_chr_man: &mut WorldChrMan,
    handle: FieldInsHandle,
) -> bool {
    if handle.is_empty() {
        return false;
    }
    let Some(target) = world_chr_man.chr_ins_by_handle_mut(&handle) else {
        return false;
    };
    target.apply_speffect(SP_SCHOLAR_SYMPATHY_DAMAGE, true);
    true
}

fn set_scholar_sympathy_speffect_damage(damage: i32) -> bool {
    if damage <= 0 {
        return false;
    }
    let Ok(param_repository) = (unsafe { SoloParamRepository::instance_mut() }) else {
        return false;
    };
    let Some(sp_effect) =
        param_repository.get_mut::<SpEffectParam>(SP_SCHOLAR_SYMPATHY_DAMAGE as u32)
    else {
        return false;
    };
    sp_effect.set_change_hp_point(damage);
    true
}

fn set_duchess_replay_speffect(payload: DuchessReplayPayload) -> bool {
    if !payload.has_effect() {
        return false;
    }
    let Ok(param_repository) = (unsafe { SoloParamRepository::instance_mut() }) else {
        return false;
    };
    let Some(sp_effect) =
        param_repository.get_mut::<SpEffectParam>(SP_DUCHESS_REPLAY_DAMAGE as u32)
    else {
        return false;
    };
    sp_effect.set_change_hp_point(payload.hp_damage.max(0));
    sp_effect.set_poizon_attack_power(payload.status[0].max(0));
    sp_effect.set_disease_attack_power(payload.status[1].max(0));
    sp_effect.set_blood_attack_power(payload.status[2].max(0));
    sp_effect.set_curse_attack_power(payload.status[3].max(0));
    sp_effect.set_freeze_attack_power(payload.status[4].max(0));
    sp_effect.set_sleep_attack_power(payload.status[5].max(0));
    sp_effect.set_madness_attack_power(payload.status[6].max(0));
    sp_effect.set_change_super_armor_point(0.0);
    sp_effect.set_change_sa_point(0.0);
    true
}

fn patch_revenant_buddy_stones_once() {
    static APPLIED: AtomicBool = AtomicBool::new(false);

    if APPLIED.swap(true, Ordering::Relaxed) {
        return;
    }

    let Ok(param_repository) = (unsafe { SoloParamRepository::instance_mut() }) else {
        APPLIED.store(false, Ordering::Relaxed);
        return;
    };

    let mut row_count = 0usize;
    for (_, row) in param_repository.rows_mut::<BuddyStoneParam>() {
        row.set_eliminate_target_entity_id(0);
        row.set_summoned_event_flag_id(0);
        row.set_overwrite_activate_region_entity_id(0);
        row_count += 1;
    }
    for buddy_param_id in REVENANT_PASSIVE_BUDDY_PARAM_IDS {
        if let Some(row) = param_repository.get_mut::<BuddyParam>(buddy_param_id) {
            row.set_npc_param_id(REVENANT_PASSIVE_INVALID_BUDDY_NPC_ID);
            row.set_npc_think_param_id(REVENANT_PASSIVE_INVALID_BUDDY_NPC_ID);
            row.set_npc_param_id_ridden(REVENANT_PASSIVE_INVALID_BUDDY_NPC_ID);
            row.set_npc_think_param_id_ridden(REVENANT_PASSIVE_INVALID_BUDDY_NPC_ID);
        }
    }

    if row_count == 0 {
        APPLIED.store(false, Ordering::Relaxed);
        return;
    }

    append_damage_log(&format!(
        "[revenant] patched BuddyStoneParam summon restriction fields rows={row_count}"
    ));
}

fn apply_duchess_replay_posture_damage(chr: &mut ChrIns, payload: DuchessReplayPayload) {
    let damage = payload.super_armor_damage.max(0.0);
    if damage <= 0.0 {
        return;
    }

    let modules = chr.modules.as_mut();
    let toughness = modules.toughness.as_mut();
    toughness.toughness = (toughness.toughness - damage).max(0.0);

    let super_armor = modules.super_armor.as_mut();
    super_armor.sa_durability = (super_armor.sa_durability - damage).max(0.0);
}

fn scholar_damage_number_pos(
    world_chr_man: &WorldChrMan,
    handle: FieldInsHandle,
) -> Option<[f32; 2]> {
    world_chr_man
        .chr_ins_by_handle(&handle)
        .and_then(scholar_target_screen_pos)
}

fn fixed_fp_restore_for_player(world_chr_man: &WorldChrMan, accumulator: &mut f32) -> i32 {
    let Some(player) = world_chr_man.main_player.as_ref() else {
        return 0;
    };
    let max_fp = player.chr_ins.modules.as_ref().data.as_ref().max_fp.max(1) as f32;
    *accumulator += max_fp * RECLUSE_BLOOD_SOUL_FIXED_FP_RESTORE_RATE;
    let restore = accumulator.floor() as i32;
    if restore > 0 {
        *accumulator -= restore as f32;
    }
    restore
}

fn apply_hp_delta_by_handle(
    world_chr_man: &mut WorldChrMan,
    handle: FieldInsHandle,
    delta: i32,
) -> i32 {
    if delta == 0 {
        return 0;
    }
    if let Some(player) = world_chr_man.main_player.as_mut() {
        if player.chr_ins.field_ins_handle == handle {
            return apply_chr_hp_delta(&mut player.chr_ins, delta);
        }
    }
    // B69 (co-op): a character this machine does not own keeps its HP on the owner's machine. Damage goes as carrier
    // bullets (coop.rs); healing another player or a remote ally has no native carrier yet and is dropped.
    if world_chr_man.chr_ins_by_handle(&handle).is_some_and(coop_chr_native) {
        if delta < 0 {
            coop_queue_hp_damage(handle, -delta);
            return delta;
        }
        return 0;
    }
    world_chr_man
        .chr_ins_by_handle_mut(&handle)
        .map(|chr| apply_chr_hp_delta(chr, delta))
        .or_else(|| {
            revenant_buddy_chr_by_handle_mut(world_chr_man, handle)
                .map(|chr| apply_chr_hp_delta(chr, delta))
        })
        .unwrap_or(0)
}

/// B69 (co-op): a SpEffect the hero logic puts on an enemy; through a carrier bullet (coop.rs) when this machine does not
/// own the enemy and the SpEffect has one, directly otherwise.
fn apply_enemy_speffect(enemy: &mut ChrIns, sp_effect: i32) {
    if coop_chr_native(enemy) && coop_queue_speffect(enemy.field_ins_handle, sp_effect) {
        return;
    }
    enemy.apply_speffect(sp_effect, true);
}

fn apply_chr_hp_delta(chr: &mut ChrIns, delta: i32) -> i32 {
    let data = chr.modules.as_mut().data.as_mut();
    let old_hp = data.hp;
    let max_hp = data.max_hp.max(1);
    let new_hp = old_hp.saturating_add(delta).clamp(0, max_hp);
    data.hp = new_hp;
    new_hp - old_hp
}

fn apply_fp_delta_by_handle(
    world_chr_man: &mut WorldChrMan,
    handle: FieldInsHandle,
    delta: i32,
) -> i32 {
    if delta == 0 {
        return 0;
    }
    if let Some(player) = world_chr_man.main_player.as_mut() {
        if player.chr_ins.field_ins_handle == handle {
            return apply_chr_fp_delta(&mut player.chr_ins, delta);
        }
    }
    world_chr_man
        .chr_ins_by_handle_mut(&handle)
        .map(|chr| apply_chr_fp_delta(chr, delta))
        .or_else(|| {
            revenant_buddy_chr_by_handle_mut(world_chr_man, handle)
                .map(|chr| apply_chr_fp_delta(chr, delta))
        })
        .unwrap_or(0)
}

fn apply_chr_fp_delta(chr: &mut ChrIns, delta: i32) -> i32 {
    let data = chr.modules.as_mut().data.as_mut();
    let old_fp = data.fp;
    let max_fp = data.max_fp.max(1);
    let new_fp = old_fp.saturating_add(delta).clamp(0, max_fp);
    data.fp = new_fp;
    new_fp - old_fp
}

fn recluse_blood_attacker_is_friendly(
    world_chr_man: &WorldChrMan,
    attacker: FieldInsHandle,
    player_handle: FieldInsHandle,
    player_team_type: u8,
) -> bool {
    if attacker.is_empty() {
        return false;
    }
    if attacker == player_handle {
        return true;
    }
    if let Some(chr) = world_chr_man.chr_ins_by_handle(&attacker) {
        return recluse_blood_chr_is_friendly(chr, player_team_type);
    }
    revenant_buddy_chr_by_handle(world_chr_man, attacker)
        .is_some_and(|chr| recluse_blood_chr_is_friendly(chr, player_team_type))
}

fn recluse_blood_chr_is_friendly(chr: &ChrIns, player_team_type: u8) -> bool {
    if player_team_type != 0 && chr.team_type == player_team_type {
        return true;
    }
    if chr.team_type == REVENANT_CONVERTED_SOUL_TEAM_TYPE {
        return true;
    }
    matches!(
        chr.chr_type,
        ChrType::Local | ChrType::WhitePhantom | ChrType::WhiteSummonNpc | ChrType::BluePhantom
    )
}

fn advance_layered_charge(layers: &mut [f32; 2], max_layers: usize, mut charge: f32) {
    for layer in layers.iter_mut().take(max_layers) {
        if charge <= 0.0 {
            break;
        }
        if *layer >= 1.0 {
            continue;
        }

        let room = 1.0 - *layer;
        let applied = charge.min(room);
        *layer += applied;
        charge -= applied;
    }
}

fn spend_skill_charge(layers: &mut [f32; 2], max_layers: usize) {
    for index in 0..max_layers {
        if layers[index] >= 1.0 {
            for shift in index..(max_layers - 1) {
                layers[shift] = layers[shift + 1];
            }
            layers[max_layers - 1] = 0.0;
            return;
        }
    }
}

fn consume_effect(
    player: &mut eldenring::cs::PlayerIns,
    active_effects: &[i32],
    sp_effect: i32,
) -> bool {
    if active_effects.contains(&sp_effect) {
        player.chr_ins.remove_speffect(sp_effect);
        true
    } else {
        false
    }
}

/// build.md B88: Guardian landing hold. Drains the gauge while DragoonJumpLandLoop plays; returns true (hold reads
/// as released) once the gauge is empty during the landing, so the full hold spends 100 % in total.
fn guardian_hold_step(role: Role, anim: i32, ultimate: &mut f32, delta: f32) -> bool {
    if role != Role::Guardian || !(anim == GUARDIAN_LAND_ANIM || anim == GUARDIAN_LAND_LOOP_ANIM) {
        return false;
    }
    if anim == GUARDIAN_LAND_LOOP_ANIM {
        *ultimate = (*ultimate - delta * GUARDIAN_HOLD_DRAIN_PER_SECOND).max(0.0);
    }
    *ultimate <= 0.0
}

/// build.md B88 diagnostics (log=1): Raider ultimate 640000 start, stele spawns, then once a second for 25 s the player
/// position and every NR stele row on the player (889140000-889149999, Terra Magica 1413000). The aura is the bullet's:
/// relic aura 889040011 creates the pulse 889040012 every 1 s (ER Terra Magica pattern), the pulse gives 889140008.
/// A probe (ae2fbf93) applied 889140008 directly: it stuck, so the row was fine; the aura never existed because
/// 889040010's launchConditionType 5 never launched it (regulation now 0).
static RAIDER_STELE_DIAG: Mutex<(u32, i32, Option<Instant>, Option<Instant>, Option<Instant>)> =
    Mutex::new((0, 0, None, None, None));
const RAIDER_ULTIMATE_ANIM: i32 = 640000;
static RAIDER_STELE_MARKERS_SEEN: AtomicU32 = AtomicU32::new(0);

/// build.md B91: the stele (AEG302_000, footprint 5.4 x 4.6 m, top 5.04 m above its base) rises under the Raider like
/// NR (bullet 889040007 falls from dummy 250, 1.51 m straight above the character root) and usually lifts them onto its
/// top. Sometimes the rise does not push the character proxy and the Raider stays inside the shell (remote logs
/// 2026-12-08: no height change after the spawn, walking inside ~2.5 m for seconds; flat ground too). Own steles only
/// (spawned within RAIDER_STELE_OWN_SECS of our 640000): from RAIDER_STELE_SETTLE to RAIDER_STELE_WATCH after the spawn,
/// a Raider still within RAIDER_STELE_INNER of the spawn point (inscribed circle) and below base + 4 m is put on the
/// top, once per stele.
static RAIDER_STELE_UNSTICK: Mutex<(u32, Option<(HavokPosition, Instant, bool)>, Option<Instant>)> =
    Mutex::new((0, None, None));
const RAIDER_STELE_OWN_SECS: f32 = 4.0;
const RAIDER_STELE_SETTLE: f32 = 1.5;
const RAIDER_STELE_WATCH: f32 = 8.0;
const RAIDER_STELE_INNER: f32 = 2.2;
const RAIDER_STELE_INSIDE_BELOW: f32 = 4.0;
const RAIDER_STELE_TOP: f32 = 5.3;

fn raider_stele_unstick(player: &mut eldenring::cs::PlayerIns, anim: i32, now: Instant) {
    let Ok(mut u) = RAIDER_STELE_UNSTICK.try_lock() else { return };
    if anim == RAIDER_ULTIMATE_ANIM {
        u.2 = Some(now);
    }
    let pos = player.chr_ins.modules.physics.position;
    let spawns = RAIDER_STELE_SPAWNS.load(Ordering::Relaxed);
    if spawns != u.0 {
        u.0 = spawns;
        let own = u.2.is_some_and(|t| (now - t).as_secs_f32() <= RAIDER_STELE_OWN_SECS);
        if own && pos.0.is_finite() && pos.1.is_finite() && pos.2.is_finite() {
            u.1 = Some((pos, now, false));
        }
    }
    let Some((base, at, done)) = u.1 else { return };
    let age = (now - at).as_secs_f32();
    if age > RAIDER_STELE_WATCH {
        u.1 = None;
        return;
    }
    if done || age < RAIDER_STELE_SETTLE {
        return;
    }
    let horizontal = ((pos.0 - base.0).powi(2) + (pos.2 - base.2).powi(2)).sqrt();
    let lift = pos.1 - base.1;
    if !(horizontal <= RAIDER_STELE_INNER && lift > -1.0 && lift < RAIDER_STELE_INSIDE_BELOW) {
        return;
    }
    let top = HavokPosition(pos.0, base.1 + RAIDER_STELE_TOP, pos.2, pos.3);
    let physics = player.chr_ins.modules.as_mut().physics.as_mut();
    physics.position = top;
    physics.last_update_position = top;
    physics.chr_proxy_pos_update_requested = true;
    u.1 = Some((base, at, true));
    log_line(format!(
        "[nightfarer] raider stele: Raider inside the stele {:.1} s after the spawn ({horizontal:.2} m from its centre, {lift:.2} m above its base) -> placed on top",
        age
    ));
}

fn raider_stele_rows(player: &eldenring::cs::PlayerIns) -> String {
    // build.md B91: a remote machine has 889140008 on the player but shows no icon and no buff. Print the row the
    // game really loaded (icon, attack rate, vfx, category/priority) with the entry timers, every other entry of the
    // same spCategory 201 (same-category rows compete), the number of entries with an icon, and the native HUD state.
    let mut rows = Vec::new();
    let mut same_category = Vec::new();
    let (mut total, mut with_icon) = (0usize, 0usize);
    for e in player.chr_ins.special_effect.entries() {
        total += 1;
        let id = e.param_id;
        let param = e.param_data.map(|p| unsafe { p.as_ref() });
        if param.is_some_and(|p| p.icon_id() >= 0) {
            with_icon += 1;
        }
        if (889140000..889150000).contains(&id) || id == 1413000 {
            rows.push(match param {
                Some(p) => format!(
                    "{id}[icon {} atk {:.3} vfx {} cat {}/{} t {:.1}/{:.1}]",
                    p.icon_id(), p.physics_attack_rate(), p.vfx_id(), p.sp_category(), p.category_priority(),
                    e.removal_timer, e.duration
                ),
                None => format!("{id}[no row]"),
            });
        } else if let Some(p) = param.filter(|p| p.sp_category() == 201) {
            same_category.push(format!("{id}:{}", p.category_priority()));
        }
    }
    let hud = unsafe { eldenring::cs::CSFeManImp::instance() }
        .map(|fe_man| format!("{:?}", fe_man.hud_state))
        .unwrap_or_else(|_| "?".into());
    format!(
        "{} | cat201 {} | entries {total} icons {with_icon} hud {hud}",
        if rows.is_empty() { "none".into() } else { rows.join(",") },
        if same_category.is_empty() { "none".into() } else { same_category.join(",") }
    )
}

fn raider_stele_diag(player: &mut eldenring::cs::PlayerIns, anim: i32, now: Instant) {
    let Ok(mut d) = RAIDER_STELE_DIAG.try_lock() else { return };
    let pos = player.chr_ins.modules.physics.position;
    if anim == RAIDER_ULTIMATE_ANIM && d.1 != RAIDER_ULTIMATE_ANIM {
        log_line(format!("[nightfarer] raider stele: ultimate 640000 start at ({:.2}, {:.2}, {:.2})", pos.0, pos.1, pos.2));
        d.2 = Some(now + Duration::from_secs(25));
    }
    d.1 = anim;
    let spawns = RAIDER_STELE_SPAWNS.load(Ordering::Relaxed);
    if spawns != d.0 {
        d.0 = spawns;
        log_line(format!("[nightfarer] raider stele: asset 302000 spawned (#{spawns}), player ({:.2}, {:.2}, {:.2}) anim {anim} | rows {}", pos.0, pos.1, pos.2, raider_stele_rows(player)));
        d.2 = Some(now + Duration::from_secs(25));
    }
    // build.md B88: per-frame first sight of the chain markers 889149007-889149012 (bullet 889040007-012 created; the
    // shooter marker lives only as long as its bullet, so 1 s samples miss the short ones)
    if d.2.is_some() {
        let start = d.4.get_or_insert(now);
        for i in 7..=12 {
            let bit = 1u32 << i;
            if RAIDER_STELE_MARKERS_SEEN.load(Ordering::Relaxed) & bit == 0 && chr_has_speffect(&player.chr_ins, 889149000 + i) {
                RAIDER_STELE_MARKERS_SEEN.fetch_or(bit, Ordering::Relaxed);
                log_line(format!("[nightfarer] raider stele chain: bullet 8890400{i:02} created (+{:.2} s)", (now - *start).as_secs_f32()));
            }
        }
    }
    let Some(until) = d.2 else { return };
    if now >= until {
        d.2 = None;
        d.4 = None;
        RAIDER_STELE_MARKERS_SEEN.store(0, Ordering::Relaxed);
        log_line("[nightfarer] raider stele: diagnostics window end");
        return;
    }
    if d.3.is_some_and(|last| (now - last).as_secs_f32() < 1.0) {
        return;
    }
    d.3 = Some(now);
    log_line(format!("[nightfarer] raider stele: player ({:.2}, {:.2}, {:.2}) anim {anim} | rows {}", pos.0, pos.1, pos.2, raider_stele_rows(player)));
}

fn consume_event_effect(
    player: &mut eldenring::cs::PlayerIns,
    active_effects: &[i32],
    config: &RoleConfig,
    offset: i32,
) -> bool {
    let shared = shared_effect(offset);
    let shared_active = consume_effect(player, active_effects, shared);
    let legacy_active = legacy_event_effect_id(config, offset)
        .is_some_and(|legacy| consume_effect(player, active_effects, legacy));
    shared_active || legacy_active
}

fn legacy_event_effect_id(config: &RoleConfig, offset: i32) -> Option<i32> {
    let legacy = config.effect(offset);
    // Undertaker's former ultimate aliases now belong to its buff and dodge outputs.
    let reserved = config.role == Role::Undertaker
        && matches!(offset, SP_ULTIMATE_CHARGED_USED | SP_ULTIMATE_UNCHARGED_USED);
    (legacy != shared_effect(offset) && !reserved).then_some(legacy)
}

/// build.md B72: apply/remove only on a change. Called every frame for the ready markers; the engine's apply on an
/// effect already present (and remove of one that is absent) still runs its SpEffect update path.
fn set_effect(player: &mut eldenring::cs::PlayerIns, sp_effect: i32, active: bool) {
    let has = chr_has_speffect(&player.chr_ins, sp_effect);
    if active && !has {
        player.apply_speffect(sp_effect, true);
    } else if !active && has {
        player.chr_ins.remove_speffect(sp_effect);
    }
}

fn remove_revenant_summon_death_effects(world_chr_man: &mut WorldChrMan) {
    if let Some(player) = world_chr_man.main_player.as_mut() {
        remove_revenant_summon_death_effects_from_player(player);
    }
}

fn remove_revenant_summon_death_effects_from_player(player: &mut eldenring::cs::PlayerIns) {
    for effect in REVENANT_SUMMON_DEATH_EFFECTS {
        player.chr_ins.remove_speffect(effect);
    }
}

fn sync_revenant_summon_active_effects(
    world_chr_man: &mut WorldChrMan,
    active_index: Option<usize>,
) {
    let Some(player) = world_chr_man.main_player.as_mut() else {
        return;
    };
    for (index, effect) in REVENANT_SUMMON_ACTIVE_EFFECTS.into_iter().enumerate() {
        set_effect(player, effect, active_index == Some(index));
    }
}

fn remove_revenant_summon_active_effects(world_chr_man: &mut WorldChrMan) {
    if let Some(player) = world_chr_man.main_player.as_mut() {
        remove_revenant_summon_active_effects_from_player(player);
    }
}

fn remove_revenant_summon_active_effects_from_player(player: &mut eldenring::cs::PlayerIns) {
    for effect in REVENANT_SUMMON_ACTIVE_EFFECTS {
        player.chr_ins.remove_speffect(effect);
    }
}

fn clear_undertaker_skill_effects(player: &mut PlayerIns) {
    set_undertaker_auto_dodge_armed(false);
    clear_undertaker_dodge_effects(player);
    for effect in [
        SP_UNDERTAKER_NORMAL_SKILL_BUFF,
        SP_UNDERTAKER_ENHANCED_SKILL_BUFF,
    ] {
        player.chr_ins.remove_speffect(effect);
    }
}

fn remove_role_outputs(player: &mut eldenring::cs::PlayerIns, config: &RoleConfig) {
    remove_relic_outputs(player, config.role);
    for offset in [
        SP_SKILL_READY_1,
        SP_SKILL_READY_2,
        SP_ULTIMATE_READY_LEGACY_70,
        SP_ULTIMATE_READY_LEGACY_100,
        SP_ULTIMATE_READY,
    ] {
        player.chr_ins.remove_speffect(config.effect(offset));
        player.chr_ins.remove_speffect(shared_effect(offset));
    }
    if config.role == Role::Recluse {
        clear_recluse_outputs(player, config);
    } else if config.role == Role::Scholar {
        clear_scholar_self_outputs(player, config);
    } else if config.role == Role::Revenant {
        remove_revenant_summon_death_effects_from_player(player);
        remove_revenant_summon_active_effects_from_player(player);
    } else if config.role == Role::Undertaker {
        clear_undertaker_skill_effects(player);
        player.chr_ins.remove_speffect(SP_UNDERTAKER_FREE_ULT_WINDOW);
    }
}

fn clear_recluse_outputs(player: &mut eldenring::cs::PlayerIns, config: &RoleConfig) {
    player
        .chr_ins
        .remove_speffect(config.effect(SP_RECLUSE_RELEASED));
    clear_recluse_absorb_outputs(player, config);
    clear_recluse_magic_outputs(player, config);
}

fn clear_recluse_absorb_outputs(player: &mut eldenring::cs::PlayerIns, config: &RoleConfig) {
    for offset in [
        SP_RECLUSE_RESTORE_FP,
        SP_RECLUSE_ABSORB_MAGIC,
        SP_RECLUSE_ABSORB_FIRE,
        SP_RECLUSE_ABSORB_LIGHTNING,
        SP_RECLUSE_ABSORB_HOLY,
    ] {
        player.chr_ins.remove_speffect(config.effect(offset));
    }
}

fn clear_recluse_magic_outputs(player: &mut eldenring::cs::PlayerIns, config: &RoleConfig) {
    for index in 0..14 {
        player
            .chr_ins
            .remove_speffect(config.effect(SP_RECLUSE_MIXED_MAGIC_BASE + index));
    }
}

fn clear_scholar_self_outputs(player: &mut eldenring::cs::PlayerIns, config: &RoleConfig) {
    for index in 0..3 {
        player
            .chr_ins
            .remove_speffect(config.effect(SP_SCHOLAR_SELF_STAGE_BASE + index));
    }
}

fn clear_scholar_enemy_outputs(enemy: &mut eldenring::cs::ChrIns, config: &RoleConfig) {
    for index in 0..3 {
        enemy.remove_speffect(config.effect(SP_SCHOLAR_ENEMY_STAGE_BASE + index));
    }
}

fn remove_all_role_outputs(player: &mut eldenring::cs::PlayerIns) {
    for config in ROLE_CONFIGS.iter() {
        remove_role_outputs(player, config);
    }
}

#[cfg(test)]
mod undertaker_skill_buff_tests {
    use super::*;

    #[test]
    fn b70_new_role_starts_with_skill_ready_and_a_returning_role_keeps_its_meters() {
        let now = Instant::now();
        let mut state = ChargeState::new(now);
        state.start_role_meters(Role::Wylder);
        assert_eq!(state.skill_layers, [1.0, 1.0]);
        assert_eq!(state.ultimate, 0.0);
        // death/reload: the marker disappears and comes back
        state.skill_layers = [0.4, 0.0];
        state.ultimate = 0.7;
        state.saved_meters = Some((Role::Wylder, state.skill_layers, state.ultimate));
        state.reset_for_role(None);
        state.reset_for_role(Some(Role::Wylder));
        state.start_role_meters(Role::Wylder);
        assert_eq!(state.skill_layers, [0.4, 0.0]);
        assert_eq!(state.ultimate, 0.7);
        // another hero
        state.start_role_meters(Role::Guardian);
        assert_eq!(state.skill_layers, [1.0, 1.0]);
        assert_eq!(state.ultimate, 0.0);
    }

    #[test]
    fn b88_uncharged_marker_window_spends_once() {
        let now = Instant::now();
        let mut state = ChargeState::new(now);
        let config = role_config(Role::Wylder);
        state.ultimate = 1.0;
        // the 0.1 s TAE window re-applies the marker on six consecutive frames
        for frame in 0..6 {
            state.spend_discounted_ultimate(config, now + Duration::from_millis(frame * 16));
        }
        assert!((state.ultimate - 0.3).abs() < 1e-5, "{}", state.ultimate);
        // Guardian's ground and air ultimates carry only the 70 % marker
        let mut guardian = ChargeState::new(now);
        guardian.ultimate = 1.0;
        guardian.spend_discounted_ultimate(role_config(Role::Guardian), now);
        assert!(role_config(Role::Guardian).discounted_ultimate);
        assert!((guardian.ultimate - 0.3).abs() < 1e-5, "{}", guardian.ultimate);
        // Guardian hold: 0.3 left after the jump drains in the landing loop, then the hold reads as released
        let mut gauge = 0.3;
        assert!(!guardian_hold_step(Role::Guardian, GUARDIAN_LAND_ANIM, &mut gauge, 1.0));
        assert!(!guardian_hold_step(Role::Guardian, GUARDIAN_LAND_LOOP_ANIM, &mut gauge, 1.0));
        assert!(guardian_hold_step(Role::Guardian, GUARDIAN_LAND_LOOP_ANIM, &mut gauge, 2.5));
        assert_eq!(gauge, 0.0);
        assert!(!guardian_hold_step(Role::Guardian, 0, &mut gauge, 1.0));
        assert!(!guardian_hold_step(Role::Wylder, GUARDIAN_LAND_LOOP_ANIM, &mut gauge, 1.0));
        // the next uncharged use (a later animation) spends again
        state.ultimate = 1.0;
        state.spend_discounted_ultimate(config, now + Duration::from_secs(3));
        assert!((state.ultimate - 0.3).abs() < 1e-5, "{}", state.ultimate);
    }

    #[test]
    fn b68_broadcast_opens_the_window_unless_it_follows_the_own_ultimate() {
        assert!(undertaker_broadcast_opens_window(None));
        assert!(!undertaker_broadcast_opens_window(Some(Duration::from_millis(1500))));
        assert!(undertaker_broadcast_opens_window(Some(Duration::from_secs(3))));
        assert_eq!(SP_ULTIMATE_BROADCAST, 709300);
        assert_eq!(SP_UNDERTAKER_FREE_ULT_WINDOW, 880917);
    }

    #[test]
    fn b67_trance_tier2_needs_45_of_nr_1000_from_hits_and_fires_once() {
        // six ordinary hits (0.008 each) pass 0.045, five do not; one kill (0.05) alone passes
        assert!(!undertaker_tier2_due(true, false, 5.0 * ULTIMATE_HIT_GAIN));
        assert!(undertaker_tier2_due(true, false, 6.0 * ULTIMATE_HIT_GAIN));
        assert!(undertaker_tier2_due(true, false, ULTIMATE_BIG_GAIN));
        assert!(!undertaker_tier2_due(true, true, 1.0));
        assert!(!undertaker_tier2_due(false, false, 1.0));
        let now = Instant::now();
        let mut state = ChargeState::new(now);
        state.undertaker_trance_charge = 0.5;
        state.undertaker_tier2_applied = true;
        state.begin_undertaker_skill(false, now);
        assert_eq!(state.undertaker_trance_charge, 0.0);
        assert!(!state.undertaker_tier2_applied);
        state.gain_ultimate(ULTIMATE_HIT_GAIN);
        assert_eq!(state.undertaker_trance_charge, ULTIMATE_HIT_GAIN);
        state.ultimate = 1.0;
        state.gain_ultimate(ULTIMATE_BIG_GAIN); // a full gauge still counts the hit's amount (NR)
        assert!(state.undertaker_trance_charge > ULTIMATE_BIG_GAIN);
    }

    #[test]
    fn buff_and_dodge_outputs_are_not_consumed_as_ultimate_aliases() {
        let config = role_config(Role::Undertaker);
        assert_eq!(config.effect(SP_ULTIMATE_CHARGED_USED), SP_UNDERTAKER_ENHANCED_SKILL_BUFF);
        assert_eq!(config.effect(SP_ULTIMATE_UNCHARGED_USED), SP_UNDERTAKER_AUTO_DODGE_TRIGGER);
        assert_eq!(legacy_event_effect_id(config, SP_ULTIMATE_CHARGED_USED), None);
        assert_eq!(legacy_event_effect_id(config, SP_ULTIMATE_UNCHARGED_USED), None);
        assert_eq!(shared_effect(SP_ULTIMATE_CHARGED_USED), 880021);
        assert_eq!(shared_effect(SP_ULTIMATE_UNCHARGED_USED), 880022);
        assert_eq!(legacy_event_effect_id(config, SP_SKILL_USED), Some(880911));
    }

    #[test]
    fn other_roles_retain_their_existing_ultimate_aliases() {
        for config in ROLE_CONFIGS.iter().filter(|config| config.role != Role::Undertaker) {
            for offset in [SP_ULTIMATE_CHARGED_USED, SP_ULTIMATE_UNCHARGED_USED] {
                let legacy = config.effect(offset);
                let expected = (legacy != shared_effect(offset)).then_some(legacy);
                assert_eq!(legacy_event_effect_id(config, offset), expected);
            }
        }
    }

    #[test]
    fn accepted_skill_selects_the_matching_buff_and_duration() {
        let now = Instant::now();
        for (enhanced, effect, seconds) in [
            (false, SP_UNDERTAKER_NORMAL_SKILL_BUFF, 8.0),
            (true, SP_UNDERTAKER_ENHANCED_SKILL_BUFF, 15.0),
        ] {
            let mut state = ChargeState::new(now);
            state.reset_for_role(Some(Role::Undertaker));
            assert_eq!(state.begin_undertaker_skill(enhanced, now), effect);
            assert_eq!(state.undertaker_buff_duration, seconds);
            assert_eq!(state.undertaker_buff_end, Some(now + Duration::from_secs_f32(seconds)));
            assert_eq!(state.skill_ready_count(role_config(Role::Undertaker)), 0);
        }
    }

    #[test]
    fn buff_countdown_keeps_its_deadline_and_ends_before_cooldown() {
        let now = Instant::now();
        let config = role_config(Role::Undertaker);
        for enhanced in [false, true] {
            let mut state = ChargeState::new(now);
            state.reset_for_role(Some(Role::Undertaker));
            state.begin_undertaker_skill(enhanced, now);
            let end = state.undertaker_buff_end.unwrap();
            state.advance_skill(config, now + Duration::from_secs(1), 1.0);
            assert_eq!(state.undertaker_buff_end, Some(end));
            assert!(!state.undertaker_auto_end_pending);
            state.advance_skill(config, end, 0.1);
            assert!(state.undertaker_buff_end.is_none());
            assert!(state.undertaker_auto_end_pending);
            assert_eq!(state.skill_layers, [0.0, 0.0]);
            state.advance_skill(config, end + Duration::from_secs(7), 7.0);
            assert_eq!(state.skill_layers, [0.5, 0.0]);
        }
    }

    #[test]
    fn role_reset_clears_the_internal_buff_and_dodge_id_is_assigned() {
        let now = Instant::now();
        let mut state = ChargeState::new(now);
        state.reset_for_role(Some(Role::Undertaker));
        state.begin_undertaker_skill(true, now);
        state.reset_for_role(Some(Role::Wylder));
        assert!(state.undertaker_buff_end.is_none());
        assert!(!state.undertaker_auto_end_pending);
        assert_eq!(SP_UNDERTAKER_AUTO_DODGE_TRIGGER, 880922);
    }
}

#[cfg(test)]
mod revenant_active_effect_tests {
    use super::{
        ChargeState, REVENANT_SUMMON_COUNT, WylderHookshotNativeResolver,
        WylderHookshotNativeResult, normalized_super_armor,
        resurrection_accumulation_teammate_is_friendly, revenant_active_effect_index,
        resurrection_accumulation_teammate_should_display, revenant_creator_request_consumed,
        revenant_debug_spawn_submission_ready,
    };
    use eldenring::cs::{ChrType, FieldInsHandle};
    use std::time::{Duration, Instant};

    #[test]
    fn revenant_spawn_submission_waits_for_delay_and_idle_creator() {
        let now = Instant::now();
        let ready_at = now + Duration::from_millis(100);

        assert!(!revenant_debug_spawn_submission_ready(
            false, false, now, ready_at,
        ));
        assert!(!revenant_debug_spawn_submission_ready(
            true,
            false,
            ready_at,
            ready_at,
        ));
        assert!(!revenant_debug_spawn_submission_ready(
            false,
            true,
            ready_at,
            ready_at,
        ));
        assert!(revenant_debug_spawn_submission_ready(
            false,
            false,
            ready_at,
            ready_at,
        ));
    }

    #[test]
    fn revenant_result_waits_for_the_submitted_creator_request_to_be_consumed() {
        assert!(!revenant_creator_request_consumed(true, true));
        assert!(revenant_creator_request_consumed(true, false));
        assert!(!revenant_creator_request_consumed(false, false));
    }

    #[test]
    fn bound_living_family_selects_its_output() {
        assert_eq!(revenant_active_effect_index(Some(0), None, Some(1.0)), Some(0));
        assert_eq!(revenant_active_effect_index(Some(1), None, Some(0.5)), Some(1));
        assert_eq!(revenant_active_effect_index(Some(2), None, Some(0.01)), Some(2));
    }

    #[test]
    fn pending_missing_dead_or_invalid_family_has_no_output() {
        assert_eq!(revenant_active_effect_index(Some(0), Some(0), Some(1.0)), None);
        assert_eq!(revenant_active_effect_index(Some(0), None, None), None);
        assert_eq!(revenant_active_effect_index(Some(0), None, Some(0.0)), None);
        assert_eq!(revenant_active_effect_index(None, None, Some(1.0)), None);
        assert_eq!(revenant_active_effect_index(Some(3), None, Some(1.0)), None);
    }

    #[test]
    fn map_refresh_clears_presence_but_preserves_family_progress() {
        let mut state = ChargeState::new(Instant::now());
        state.revenant_active_summon = Some(1);
        state.revenant_effect_mask = 0b010;
        state.revenant_summon_hp = [0.25, 0.5, 0.75];
        state.revenant_summon_handles = [Some(FieldInsHandle::none()); REVENANT_SUMMON_COUNT];
        state.revenant_summon_effect_seen = [false; REVENANT_SUMMON_COUNT];
        state.revenant_summon_death_locked = [true, false, true];
        state.revenant_summon_restore_timer = [1.0, 2.0, 3.0];
        state.revenant_buddy_count = 1;
        state.revenant_known_buddy_handles = vec![FieldInsHandle::none()];
        state.revenant_bind_baseline = vec![FieldInsHandle::none()];
        state.revenant_pending_summon_bind = Some(1);

        state.reset_revenant_presence_for_map_refresh();

        assert_eq!(state.revenant_active_summon, None);
        assert_eq!(state.revenant_effect_mask, 0);
        assert_eq!(state.revenant_summon_handles, [None; REVENANT_SUMMON_COUNT]);
        assert_eq!(state.revenant_summon_effect_seen, [true; REVENANT_SUMMON_COUNT]);
        assert_eq!(state.revenant_summon_restore_timer, [0.0; REVENANT_SUMMON_COUNT]);
        assert_eq!(state.revenant_buddy_count, 0);
        assert!(state.revenant_known_buddy_handles.is_empty());
        assert!(state.revenant_bind_baseline.is_empty());
        assert_eq!(state.revenant_pending_summon_bind, None);
        assert!(state.revenant_map_refresh_cleanup_pending);
        assert_eq!(state.revenant_summon_hp, [0.25, 0.5, 0.75]);
        assert_eq!(state.revenant_summon_death_locked, [true, false, true]);
    }

    #[test]
    fn super_armor_ratio_is_clamped_and_sanitized() {
        assert_eq!(normalized_super_armor(100.0, 100.0), 1.0);
        assert_eq!(normalized_super_armor(50.0, 100.0), 0.5);
        assert_eq!(normalized_super_armor(150.0, 100.0), 1.0);
        assert_eq!(normalized_super_armor(-10.0, 100.0), 0.0);
        assert_eq!(normalized_super_armor(10.0, 0.0), 0.0);
        assert_eq!(normalized_super_armor(f32::NAN, 100.0), 0.0);
        assert_eq!(normalized_super_armor(10.0, f32::INFINITY), 0.0);
    }

    #[test]
    fn resurrection_teammates_accept_coop_player_types_and_explicit_same_team() {
        for chr_type in [
            ChrType::Local,
            ChrType::WhitePhantom,
            ChrType::BluePhantom,
        ] {
            assert!(resurrection_accumulation_teammate_is_friendly(
                chr_type, 0, 0
            ));
        }
        assert!(resurrection_accumulation_teammate_is_friendly(
            ChrType::Arena,
            47,
            47
        ));
    }

    #[test]
    fn resurrection_teammates_reject_hostile_and_npc_player_types() {
        for chr_type in [
            ChrType::Duelist,
            ChrType::BloodyFinger,
            ChrType::Recusant,
            ChrType::FesteringBloodyFinger,
            ChrType::Npc,
            ChrType::WhiteSummonNpc,
            ChrType::Ghost,
        ] {
            assert!(!resurrection_accumulation_teammate_is_friendly(
                chr_type, 0, 0
            ));
        }
        assert!(!resurrection_accumulation_teammate_is_friendly(
            ChrType::BloodyFinger,
            47,
            47
        ));
    }

    #[test]
    fn resurrection_teammate_display_requires_remote_visible_friendly_with_effect() {
        assert!(resurrection_accumulation_teammate_should_display(
            false, false, true, true, true
        ));
        assert!(!resurrection_accumulation_teammate_should_display(
            true, false, true, true, true
        ));
        assert!(!resurrection_accumulation_teammate_should_display(
            false, true, true, true, true
        ));
        assert!(!resurrection_accumulation_teammate_should_display(
            false, false, false, true, true
        ));
        assert!(!resurrection_accumulation_teammate_should_display(
            false, false, true, false, true
        ));
        assert!(!resurrection_accumulation_teammate_should_display(
            false, false, true, true, false
        ));
    }

    #[test]
    fn hookshot_first_enemy_result_is_latched_once() {
        let mut resolver = WylderHookshotNativeResolver::default();
        assert_eq!(resolver.update(true, None), None);
        assert_eq!(
            resolver.update(true, Some(WylderHookshotNativeResult::PullToEnemy)),
            Some(WylderHookshotNativeResult::PullToEnemy)
        );
        assert_eq!(
            resolver.update(true, Some(WylderHookshotNativeResult::PullEnemy)),
            None
        );
    }

    #[test]
    fn hookshot_inactive_edge_resets_the_previous_result() {
        let mut resolver = WylderHookshotNativeResolver::default();
        assert_eq!(
            resolver.update(true, Some(WylderHookshotNativeResult::PullEnemy)),
            Some(WylderHookshotNativeResult::PullEnemy)
        );
        assert_eq!(resolver.update(false, None), None);
        assert_eq!(
            resolver.update(true, Some(WylderHookshotNativeResult::PullToEnemy)),
            Some(WylderHookshotNativeResult::PullToEnemy)
        );
    }
}

#[cfg(test)]
mod wylder_hookshot_movement_stop_tests {
    use super::{
        HavokPosition, WylderHookshotCapsule, WylderHookshotMovementDestination,
        WylderHookshotMovementStopDetector, wylder_hookshot_capsule_from_values,
        wylder_hookshot_capsules_touch,
    };
    use std::time::{Duration, Instant};

    #[test]
    fn close_destination_waits_for_the_startup_grace_period() {
        let now = Instant::now();
        let target = HavokPosition::from_xyz(10.0, 0.0, 0.0);
        let mut detector = WylderHookshotMovementStopDetector::default();
        detector.begin(
            Some(WylderHookshotMovementDestination::Point(target)),
            HavokPosition::from_xyz(0.0, 0.0, 0.0),
            now,
        );

        assert!(!detector.sample(
            HavokPosition::from_xyz(9.2, 0.0, 0.0),
            Some(target),
            None,
            None,
            now + Duration::from_millis(40),
        ));
        assert!(detector.sample(
            HavokPosition::from_xyz(9.2, 0.0, 0.0),
            Some(target),
            None,
            None,
            now + Duration::from_millis(100),
        ));
    }

    #[test]
    fn crossing_the_target_plane_stops_even_after_a_large_frame_step() {
        let now = Instant::now();
        let target = HavokPosition::from_xyz(10.0, 0.0, 0.0);
        let mut detector = WylderHookshotMovementStopDetector::default();
        detector.begin(
            Some(WylderHookshotMovementDestination::Point(target)),
            HavokPosition::from_xyz(0.0, 0.0, 0.0),
            now,
        );

        assert!(!detector.sample(
            HavokPosition::from_xyz(0.0, 0.0, 0.0),
            Some(target),
            None,
            None,
            now,
        ));
        assert!(!detector.sample(
            HavokPosition::from_xyz(8.0, 0.0, 0.0),
            Some(target),
            None,
            None,
            now + Duration::from_millis(100),
        ));
        assert!(detector.sample(
            HavokPosition::from_xyz(11.5, 0.0, 0.0),
            Some(target),
            None,
            None,
            now + Duration::from_millis(120),
        ));
    }

    #[test]
    fn moving_away_after_the_closest_point_stops_the_pull() {
        let now = Instant::now();
        let target = HavokPosition::from_xyz(10.0, 0.0, 0.0);
        let mut detector = WylderHookshotMovementStopDetector::default();
        detector.begin(
            Some(WylderHookshotMovementDestination::Point(target)),
            HavokPosition::from_xyz(0.0, 0.0, 0.0),
            now,
        );

        assert!(!detector.sample(
            HavokPosition::from_xyz(0.0, 0.0, 0.0),
            Some(target),
            None,
            None,
            now,
        ));
        assert!(!detector.sample(
            HavokPosition::from_xyz(8.0, 0.0, 0.0),
            Some(target),
            None,
            None,
            now + Duration::from_millis(100),
        ));
        assert!(detector.sample(
            HavokPosition::from_xyz(7.7, 0.0, 0.0),
            Some(target),
            None,
            None,
            now + Duration::from_millis(120),
        ));
    }

    #[test]
    fn stop_request_is_emitted_only_once_per_activation() {
        let now = Instant::now();
        let target = HavokPosition::from_xyz(2.0, 0.0, 0.0);
        let mut detector = WylderHookshotMovementStopDetector::default();
        detector.begin(
            Some(WylderHookshotMovementDestination::Enemy(
                eldenring::cs::FieldInsHandle::none(),
            )),
            HavokPosition::from_xyz(0.0, 0.0, 0.0),
            now,
        );

        assert!(detector.sample(
            HavokPosition::from_xyz(0.6, 0.0, 0.0),
            Some(target),
            None,
            None,
            now + Duration::from_millis(100),
        ));
        assert!(!detector.sample(
            HavokPosition::from_xyz(0.8, 0.0, 0.0),
            Some(target),
            None,
            None,
            now + Duration::from_millis(120),
        ));
    }

    #[test]
    fn npc_chr_capsule_values_take_priority_with_hit_capsule_fallback() {
        assert_eq!(
            wylder_hookshot_capsule_from_values(1.9, 0.4, 3.0, 0.8),
            Some(WylderHookshotCapsule {
                height: 1.9,
                radius: 0.4,
            })
        );
        assert_eq!(
            wylder_hookshot_capsule_from_values(f32::NAN, 0.0, 3.0, 0.8),
            Some(WylderHookshotCapsule {
                height: 3.0,
                radius: 0.8,
            })
        );
        assert_eq!(
            wylder_hookshot_capsule_from_values(f32::NAN, 0.0, f32::INFINITY, -1.0),
            None
        );
    }

    #[test]
    fn capsule_contact_scales_with_enemy_radius_and_requires_vertical_overlap() {
        let player = WylderHookshotCapsule {
            height: 1.9,
            radius: 0.4,
        };
        let small_enemy = WylderHookshotCapsule {
            height: 1.9,
            radius: 0.4,
        };
        let large_enemy = WylderHookshotCapsule {
            height: 5.0,
            radius: 2.5,
        };
        let origin = HavokPosition::from_xyz(0.0, 0.0, 0.0);

        assert!(wylder_hookshot_capsules_touch(
            origin,
            player,
            HavokPosition::from_xyz(0.99, 0.0, 0.0),
            small_enemy,
        ));
        assert!(!wylder_hookshot_capsules_touch(
            origin,
            player,
            HavokPosition::from_xyz(1.05, 0.0, 0.0),
            small_enemy,
        ));
        assert!(wylder_hookshot_capsules_touch(
            origin,
            player,
            HavokPosition::from_xyz(3.0, 0.0, 0.0),
            large_enemy,
        ));
        assert!(!wylder_hookshot_capsules_touch(
            origin,
            player,
            HavokPosition::from_xyz(0.5, 2.2, 0.0),
            small_enemy,
        ));
    }
}

/// Diagnostics budget for the Transplantation nightfarer port (B46).
static NF_DIAG_COUNT: AtomicU32 = AtomicU32::new(0);

/// build.md B88 diagnostics (log=1): a spirit ash summoned with an item, then a family summon: the first press removes
/// the ash without the family, later presses do nothing. Logs the native summon manager and the buddy groups whenever
/// they or the family trigger/present markers change.
static REVENANT_BUDDY_DIAG: Mutex<String> = Mutex::new(String::new());
fn revenant_buddy_diag(
    world_chr_man: &WorldChrMan,
    active_effects: &[i32],
    active: Option<usize>,
    pending: Option<usize>,
) {
    let m = &world_chr_man.summon_buddy_manager;
    let groups: Vec<String> = m
        .groups
        .iter()
        .flat_map(|entry| entry.second.iter())
        .map(|g| {
            let chr = unsafe { g.chr_ins.as_ref() };
            format!("{}{}", g.buddy_param_id, if g.disappear_requested { "(out)" } else { "" })
                + if chr.field_ins_handle.is_empty() { "/no-chr" } else { "" }
        })
        .collect();
    let markers: Vec<i32> = active_effects
        .iter()
        .copied()
        .filter(|id| REVENANT_SUMMON_EFFECTS.contains(id) || REVENANT_SUMMON_ACTIVE_EFFECTS.contains(id))
        .collect();
    let line = format!(
        "req sp {} active sp {} out {} goods req {} active {} alive {} | groups {:?} | markers {:?} | dll active {:?} pending {:?}",
        m.request_summon_speffect_id,
        m.active_summon_speffect_id,
        m.disappear_requested,
        m.requested_summon_goods_id,
        m.active_summon_goods_id,
        m.player_has_alive_summon,
        groups,
        markers,
        active,
        pending,
    );
    let Ok(mut last) = REVENANT_BUDDY_DIAG.try_lock() else { return };
    if *last != line {
        log_line(format!("[revenant] buddy: {line} (item cooldown {:.2})", m.item_use_cooldown_timer));
        *last = line;
    }
}

const REVENANT_RESUMMON_CLEAR_SECONDS: f32 = 0.3;
const REVENANT_RESUMMON_GIVE_UP_SECONDS: f32 = 6.0;
static REVENANT_FOREIGN_HANDLES: Mutex<Vec<FieldInsHandle>> = Mutex::new(Vec::new());

/// Alive summon handles that may be family members, and whether another summon (not a family BuddyParam) is out.
fn revenant_split_foreign_buddies(world_chr_man: &WorldChrMan) -> (Vec<FieldInsHandle>, bool) {
    let alive = revenant_alive_buddy_handles(world_chr_man);
    let mut group_foreign = false;
    let Ok(mut foreign) = REVENANT_FOREIGN_HANDLES.lock() else { return (alive, false) };
    for group in world_chr_man.summon_buddy_manager.groups.iter().flat_map(|entry| entry.second.iter()) {
        if REVENANT_BUDDY_PARAM_IDS.iter().any(|id| *id as i32 == group.buddy_param_id) {
            continue;
        }
        group_foreign = true;
        let chr = unsafe { group.chr_ins.as_ref() };
        if !chr.field_ins_handle.is_empty() && !foreign.contains(&chr.field_ins_handle) {
            foreign.push(chr.field_ins_handle);
        }
    }
    foreign.retain(|h| alive.contains(h));
    let family: Vec<FieldInsHandle> = alive.into_iter().filter(|h| !foreign.contains(h)).collect();
    (family, group_foreign || !foreign.is_empty())
}
