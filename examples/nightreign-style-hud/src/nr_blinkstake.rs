// Nightreign Undertaker ultimate BlinkStake flight for the local player (B50)
// (Transplantation feat-nr-nightfarers-to-er, batch 3 / a909; static RE:
// Saved/mod-probe/feat-nr-nightfarers-to-er/20261119-batch3-undertaker/re/README.md).
//
// NR keeps the flight in CS::CSChrBonePileModule (module bag slot 0x38, [chr+0x1B8]+0x1C0, size 0x48):
//   TAE 1026 (first frame, main player): pick the target (lock-on chr -> its lock point; else a 0.5 m sphere cast from
//            camera pos + 2.8 m along the camera forward, 50 m: chr -> bone point, map/asset -> hit point, nothing -> end
//            point). Grounded and camera pitch in [-25 deg, 0] -> cast horizontally.
//   TAE 1027 (every frame of its window): action flag bit 62. While set, the pad manipulator faces the target (yaw +
//            pitch) with forward move input, and the physics step rotates the animation root motion by the pitch to the
//            target point, so the clip's own forward motion flies straight at it (no engine speed constant).
//   target point = resolved point - 1.4 m * up (PlayerCommonParam+0x1EC).
//   env 423 = pitch deg / 90 * 100 (clamped +-100; only for the BlinkStake_Up/Down blend, whose weights NR HKS keeps 0)
//   env 424 = |player - target point| in cm (-1 when no target / outside the 1027 window)
//   env 425 = arrived: one-frame pulse set when the flight attack (AtkParam PlayerCommonParam+0x204 = 700000450,
//            judge 7450) hits the target character; cleared at the next frame start.
// HKS (BlinkStakeStart_onUpdate / AirBlinkStakeStart_onUpdate): env(425) -> W_BlinkStakeFinish;
//      env(1116, 709100) and env(424) < 150 -> W_BlinkStakeFinish.
//
// ER has none of it. GA's script extension answers unknown env ids itself (B24), so the results are player
// SpEffects that the Nightfarer core reads with env(1116, ...):
//   883910 = env 425 (arrived), 883911 = "env 424 < 150" (near the point, or no target; HKS also checks 709100).
//
// Integration (all files are include!()d into one crate namespace):
//   1. nr_velocity.rs nrv_event_hook (ER 0x42e79b): also pass raw 1026/1027 of the local player:
//          if kind == 1026 || kind == 1027 { if chr == NRV_PLAYER_CHR { blinkstake_event(kind, first); } return; }
//      (the TAE must keep 1026/1027 raw: nightfarer-tae-map keepRawTypes += [1026, 1027]).
//   2. damage.rs apply_camera_directed_position_hook (ER 0x467ed9 position write, rbx = physics, xmm0 = next pos):
//          if apply_blinkstake_steering(regs) { return; }      // before apply_hookshot_steering
//   3. damage.rs undertaker_hit_dispatch_destination (HitIns dispatch, rcx = victim damage module, rdx = source chr,
//      r8 = damage data, [r8+0x40] atk id, [r8+0x44] table 1 = PC): first line
//          note_blinkstake_hit(regs.rdx as usize, regs.rcx as usize, regs.r8 as usize);
//      (the hook is installed for the auto-dodge; this only reads, the dispatch decision is unchanged).
//   4. nr_fookshot.rs update_native_fookshot (per frame, before behavior): update_blinkstake(world_chr_man);
//   5. regulation: SpEffect 883910/883911 (clone GA 883129), and the flight hit's GA AtkParam id below.

/// Player-side markers for the HKS (GA SpEffect 883900-883999 is free; 8831xx is Wylder's).
const BS_SP_ARRIVED: i32 = 883910; // env 425
const BS_SP_NEAR: i32 = 883911; // env 424 < 150 (or no target)
/// GA AtkParam_Pc id of NR AtkParam 700000450 (PlayerCommonParam+0x204, behavior judge 7450). Proposed fixed id: the
/// Undertaker closure plan pins it as a custom row (fromNr 700000450) so the DLL constant stays valid across reruns.
const BS_FLIGHT_ATK_ID: i32 = 889099450;
const BS_ATK_TABLE_PC: i32 = 1;
const BS_DAMAGE_ATK_ID_OFFSET: usize = 0x40;
const BS_DAMAGE_ATK_TABLE_OFFSET: usize = 0x44;
/// NR PlayerCommonParam row 0 (raw read of the 2026-11 NR regulation): +0x1EC, +0x1F8, +0x1FC, +0x200, +0x2E8.
const BS_TARGET_DROP: f32 = 1.4;
const BS_CAST_START: f32 = 2.8;
const BS_CAST_LENGTH: f32 = 50.0;
const BS_CAST_RADIUS: f32 = 0.5;
const BS_FLAT_PITCH_DEG: f32 = 25.0;
/// HKS threshold of env 424 (cm).
const BS_NEAR_DISTANCE: f32 = 1.5;
/// 1027 is dispatched every frame of its window; the window counts as open while seen within this time.
const BS_WINDOW_KEEP_SECS: f32 = 0.1;
/// NR's env 425 is a one-frame pulse; keep the marker a little so the HKS sees it on its next update.
const BS_ARRIVED_KEEP_SECS: f32 = 0.15;
const BS_MAX_STEP: f32 = 2.0;

#[derive(Clone, Copy, Debug)]
enum BsTarget {
    Chr(FieldInsHandle),
    Point([f32; 3]),
}

struct BsState {
    target: Option<BsTarget>,
    /// Resolved target point (already lowered by BS_TARGET_DROP), refreshed every frame.
    point: Option<[f32; 3]>,
    window: Option<Instant>,
    arrived: Option<Instant>,
    /// Damage module of a character target, for the hit test (NR 0x421f60 compares handles).
    target_damage_module: usize,
    physics: usize,
    logged: bool,
}

static BS_STATE: Mutex<BsState> = Mutex::new(BsState {
    target: None,
    point: None,
    window: None,
    arrived: None,
    target_damage_module: 0,
    physics: 0,
    logged: false,
});
/// Bits seen by the event hook since the last update: 1 = 1026 first frame, 2 = 1027.
static BS_SEEN: AtomicU32 = AtomicU32::new(0);
static BS_ARRIVED_PULSE: AtomicBool = AtomicBool::new(false);

/// Integration 1: raw TAE events of the local player at the ER instant-event dispatch.
fn blinkstake_event(kind: u32, first: bool) {
    match kind {
        1026 if first => {
            BS_SEEN.fetch_or(1, Ordering::Relaxed);
        }
        1027 => {
            BS_SEEN.fetch_or(2, Ordering::Relaxed);
        }
        _ => {}
    }
}

/// Integration 3: NR 0x43d260 -> 0x43e584. Only the local player's flight attack on its own target counts.
fn note_blinkstake_hit(source_chr: usize, victim_damage_module: usize, damage_data: usize) {
    if source_chr == 0 || damage_data == 0 || victim_damage_module == 0 {
        return;
    }
    if source_chr != NRV_PLAYER_CHR.load(Ordering::Relaxed) {
        return;
    }
    let (atk, table) = unsafe {
        (read_i32(damage_data + BS_DAMAGE_ATK_ID_OFFSET), read_i32(damage_data + BS_DAMAGE_ATK_TABLE_OFFSET))
    };
    if atk != BS_FLIGHT_ATK_ID || table != BS_ATK_TABLE_PC {
        return;
    }
    let Ok(st) = BS_STATE.try_lock() else { return };
    if st.target_damage_module != 0 && st.target_damage_module == victim_damage_module {
        BS_ARRIVED_PULSE.store(true, Ordering::Relaxed);
    }
}

/// NR 0x420ac0. Lock-on first; otherwise the camera cast (ER: ray casts; the 0.5 m sphere is approximated by picking
/// an enemy whose lock point lies within its radius + 0.5 m of the camera segment, nearest along the segment).
fn blinkstake_pick_target(world_chr_man: &WorldChrMan, player: &PlayerIns) -> BsTarget {
    let lock = player.locked_on_enemy;
    if !lock.is_empty() && world_chr_man.chr_ins_by_handle(&lock).is_some() {
        return BsTarget::Chr(lock);
    }
    let fallback_forward = {
        let p = chr_position(&player.chr_ins);
        BsTarget::Point([p[0], p[1], p[2]])
    };
    let Ok(camera) = (unsafe { CSCamera::instance() }) else { return fallback_forward };
    let cam = camera.pers_cam_1.as_ref();
    let origin = cam.position();
    let f = cam.forward();
    let mut dir = [f.0, f.1, f.2];
    let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if !len.is_finite() || len < 1e-3 {
        return fallback_forward;
    }
    dir = [dir[0] / len, dir[1] / len, dir[2] / len];
    // NR: grounded and aiming slightly down (pitch in [-25, 0] deg) -> horizontal
    let phys = player.chr_ins.modules.as_ref().physics.as_ref() as *const _ as usize;
    let grounded = nrv_read::<u8>(phys + 0x92) != 0;
    let pitch = dir[1].clamp(-1.0, 1.0).asin().to_degrees();
    if grounded && pitch <= 0.0 && pitch >= -BS_FLAT_PITCH_DEG {
        let h = (dir[0] * dir[0] + dir[2] * dir[2]).sqrt();
        if h > 1e-4 {
            dir = [dir[0] / h, 0.0, dir[2] / h];
        }
    }
    let start = [origin.0 + dir[0] * BS_CAST_START, origin.1 + dir[1] * BS_CAST_START, origin.2 + dir[2] * BS_CAST_START];

    // characters along the segment (NR: sphere cast hit on a hostile chr -> bone + local point)
    let mut best: Option<(FieldInsHandle, f32)> = None;
    for entry in world_chr_man.chr_inses_by_distance().iter().take(WYLDER_SKILL_LOCK_MAX_DISTANCE_ENTRIES) {
        let chr = unsafe { entry.chr_ins.as_ref() };
        // hidden / staged characters (no model) and Restage phantom clones are not targets (B53)
        if scholar_reject_reason(chr).is_some()
            || chr.chr_type == eldenring::cs::ChrType::BloodstainGhost
            || recluse_model_aabb_y(chr).is_none()
        {
            continue;
        }
        let p = hookshot_lock_world_point(chr);
        let rel = [p.0 - start[0], p.1 - start[1], p.2 - start[2]];
        let along = rel[0] * dir[0] + rel[1] * dir[1] + rel[2] * dir[2];
        if !(0.0..=BS_CAST_LENGTH).contains(&along) {
            continue;
        }
        let off = [rel[0] - dir[0] * along, rel[1] - dir[1] * along, rel[2] - dir[2] * along];
        let miss = (off[0] * off[0] + off[1] * off[1] + off[2] * off[2]).sqrt();
        let radius = chr.modules.as_ref().physics.as_ref().hit_radius.max(0.3);
        if miss <= radius + BS_CAST_RADIUS && best.is_none_or(|(_, b)| along < b) {
            best = Some((chr.field_ins_handle, along));
        }
    }

    // map (NR: map or unbreakable asset stops the cast; breakable assets with defense < 90 are passed through)
    let mut map_hit: Option<([f32; 3], f32)> = None;
    if let Ok(havok) = unsafe { CSHavokMan::instance() } {
        let o = HavokPosition(start[0], start[1], start[2], 0.0);
        let delta = PositionDelta(dir[0] * BS_CAST_LENGTH, dir[1] * BS_CAST_LENGTH, dir[2] * BS_CAST_LENGTH);
        for filter in WYLDER_SKILL_LOCK_WALL_FILTERS {
            if let Some(hit) = havok.phys_world.as_ref().cast_ray(filter, &o, delta, player) {
                let d = distance_havok(o, hit);
                if d.is_finite() && map_hit.is_none_or(|(_, b)| d < b) {
                    map_hit = Some(([hit.0, hit.1, hit.2], d));
                }
            }
        }
    }
    match (best, map_hit) {
        (Some((h, along)), Some((_, wall))) if along <= wall => BsTarget::Chr(h),
        (Some((h, _)), None) => BsTarget::Chr(h),
        (_, Some((p, _))) => BsTarget::Point(p),
        (None, None) => {
            let end = BS_CAST_LENGTH + BS_CAST_RADIUS;
            BsTarget::Point([start[0] + dir[0] * end, start[1] + dir[1] * end, start[2] + dir[2] * end])
        }
    }
}

/// NR 0x421260: the point the flight aims at (lock point / point) minus 1.4 m.
fn blinkstake_point(world_chr_man: &WorldChrMan, target: BsTarget) -> Option<([f32; 3], usize)> {
    match target {
        BsTarget::Chr(handle) => world_chr_man.chr_ins_by_handle(&handle).map(|chr| {
            let p = hookshot_lock_world_point(chr);
            let modules = unsafe { std::ptr::read_unaligned((chr as *const ChrIns as usize + CHR_MODULE_BAG_OFFSET) as *const usize) };
            let dmg = if modules != 0 { unsafe { std::ptr::read_unaligned((modules + MODULE_DAMAGE_OFFSET) as *const usize) } } else { 0 };
            ([p.0, p.1 - BS_TARGET_DROP, p.2], dmg)
        }),
        BsTarget::Point(p) => Some(([p[0], p[1] - BS_TARGET_DROP, p[2]], 0)),
    }
}

/// Integration 4: per frame before behavior.
fn update_blinkstake(world_chr_man: &mut WorldChrMan) {
    let seen = BS_SEEN.swap(0, Ordering::Relaxed);
    let now = Instant::now();
    let Some(player) = world_chr_man.main_player.as_ref() else { return };
    let undertaker = chr_has_speffect(&player.chr_ins, 880900);
    let Ok(mut st) = BS_STATE.lock() else { return };
    if !undertaker {
        if st.target.is_some() || st.window.is_some() {
            *st = BsState { target: None, point: None, window: None, arrived: None, target_damage_module: 0, physics: 0, logged: false };
        }
    } else {
        if seen & 1 != 0 {
            let t = blinkstake_pick_target(world_chr_man, player);
            st.target = Some(t);
            st.arrived = None;
            st.logged = false;
            log_line(format!("[nightfarer] blinkstake target {t:?}"));
        }
        if seen & 2 != 0 {
            st.window = Some(now);
        }
        st.physics = player.chr_ins.modules.as_ref().physics.as_ref() as *const _ as usize;
        let resolved = st.target.and_then(|t| blinkstake_point(world_chr_man, t));
        st.point = resolved.map(|r| r.0);
        st.target_damage_module = resolved.map(|r| r.1).unwrap_or(0);
        if BS_ARRIVED_PULSE.swap(false, Ordering::Relaxed) {
            st.arrived = Some(now);
            log_line("[nightfarer] blinkstake arrived (flight hit on target)");
        }
    }
    let in_window = st.window.is_some_and(|t| (now - t).as_secs_f32() <= BS_WINDOW_KEEP_SECS);
    let player_pos = chr_position(&player.chr_ins);
    let near = in_window
        && match st.point {
            None => true, // NR env 424 = -1 without a target
            Some(p) => {
                let d = ((p[0] - player_pos[0]).powi(2) + (p[1] - player_pos[1]).powi(2) + (p[2] - player_pos[2]).powi(2)).sqrt();
                !d.is_finite() || d < BS_NEAR_DISTANCE
            }
        };
    let arrived = undertaker && st.arrived.is_some_and(|t| (now - t).as_secs_f32() <= BS_ARRIVED_KEEP_SECS);
    if !in_window && st.window.is_some() && st.arrived.is_none_or(|t| (now - t).as_secs_f32() > BS_ARRIVED_KEEP_SECS) {
        // window over: the next 1026 picks a new target
        st.window = None;
        st.target = None;
        st.point = None;
        st.target_damage_module = 0;
    }
    drop(st);
    if let Some(player) = world_chr_man.main_player.as_mut() {
        for (sp, want) in [(BS_SP_ARRIVED, arrived), (BS_SP_NEAR, undertaker && near)] {
            let has = chr_has_speffect(&player.chr_ins, sp);
            if want && !has {
                player.chr_ins.apply_speffect(sp, true);
            } else if !want && has {
                player.chr_ins.remove_speffect(sp);
            }
        }
    }
}

/// Integration 2: NR 0x46fa51..0x46fa83 (root motion rotated by the pitch to the target) + 0x3b8455 (face the target),
/// done at the ER position write like hookshot_steer.rs: the step keeps the animation's horizontal length (gravity's
/// vertical share is left out: NR rotates only the root-motion part) and points straight at the target point.
fn apply_blinkstake_steering(regs: *mut ilhook::x64::Registers) -> bool {
    let Ok(st) = BS_STATE.try_lock() else { return false };
    let physics = unsafe { (*regs).rbx as usize };
    if physics == 0 || physics != st.physics {
        return false;
    }
    let in_window = st.window.is_some_and(|t| t.elapsed().as_secs_f32() <= BS_WINDOW_KEEP_SECS);
    let Some(dest) = st.point.filter(|_| in_window) else { return false };
    drop(st);
    let old = unsafe {
        [
            read_f32(physics + CAMERA_DIRECTED_POSITION_OFFSET),
            read_f32(physics + CAMERA_DIRECTED_POSITION_OFFSET + 0x4),
            read_f32(physics + CAMERA_DIRECTED_POSITION_OFFSET + 0x8),
        ]
    };
    let xmm = unsafe { (*regs).xmm0 };
    let next = [xmm_f32(xmm, 0), xmm_f32(xmm, 1), xmm_f32(xmm, 2)];
    let native = [next[0] - old[0], next[1] - old[1], next[2] - old[2]];
    let step = (native[0] * native[0] + native[2] * native[2]).sqrt();
    if old.iter().chain(next.iter()).any(|v| !v.is_finite()) || !step.is_finite() || step > BS_MAX_STEP {
        return false;
    }
    let d = [dest[0] - old[0], dest[1] - old[1], dest[2] - old[2]];
    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if !dist.is_finite() || dist < 1e-4 {
        return false;
    }
    // face the target (NR pad manipulator: yaw and pitch; ER keeps the body upright, yaw only)
    let horiz = (d[0] * d[0] + d[2] * d[2]).sqrt();
    if step > 1e-3 && horiz > 0.05 {
        let err = wrap_angle(d[0].atan2(d[2]) - native[0].atan2(native[2]));
        if err.abs() > HOOKSHOT_TURN_EPSILON {
            unsafe { rotate_physics_yaw(physics, err) };
        }
    }
    // NR does not stop short (arrival comes from the hit / the HKS 1.5 m test); do not overshoot the point
    let mv = step.min(dist) / dist;
    let new = [old[0] + d[0] * mv, old[1] + d[1] * mv, old[2] + d[2] * mv];
    unsafe {
        (*regs).xmm0 = set_xmm_f32((*regs).xmm0, 0, new[0]);
        (*regs).xmm0 = set_xmm_f32((*regs).xmm0, 1, new[1]);
        (*regs).xmm0 = set_xmm_f32((*regs).xmm0, 2, new[2]);
    }
    true
}
