// Nightreign TimeAct event 530 `InvokeChrPhysicsVelocity` for the local player (Transplantation
// feat-nr-nightfarers-to-er, B33; static RE: Saved/.../20261118-velocity530-re/README.md).
//
// NR: on the first frame of a 530 window the row id becomes a pending request; the next physics velocity
// step applies it once (v.xz *= hScale, v.y *= vScale, v += R(chr) * R_y(angle) * (0, vChange, -hChange)) and
// the row's FallControl then runs every frame while falling until landing (or the next 530). ER has no 530
// case (dispatch default 0x42ebc4) and no FallControl, and its fall readback clamps upward speed to 1 m/s.
//
// Here: E1 (0x42e79b) records the row of a raw 530 event of the local player; E2 (0x46779e, before
// `movaps xmm7,[rsp+0x50]`) owns the velocity while a row is active: impulse, then gravity + 0.95^(30dt)
// horizontal decay (ER's own readback steps) + FallControl, written back to [rsp+0x50] each frame, so the
// ER clamps never see it. Only rows of the ported hero moves are emulated (NRV_ROW_WHITELIST): GA already
// carries raw NR 530 events in other moves (super jump 3000-3010, 131, 500/501) whose behavior must not change.

include!("nr_velocity_table.rs");

const NRV_EVENT_HOOK_RVA: usize = 0x42e79b;
const NRV_EVENT_HOOK_BYTES: [u8; 7] = [0x8b, 0x02, 0x3d, 0x2c, 0x01, 0x00, 0x00];
const NRV_VELOCITY_HOOK_RVA: usize = 0x46779e;
const NRV_VELOCITY_HOOK_BYTES: [u8; 5] = [0x0f, 0x28, 0x7c, 0x24, 0x50];
/// Wylder: air ultimate 605000 (11000/11001), hookshot jump 202060-202062 (11002-11004).
/// Guardian: ultimate dive 610000/615000 (11010/11011).
const NRV_ROW_WHITELIST: &[i32] = &[11000, 11001, 11002, 11003, 11004, 11010, 11011, 11020, 10010, 11030, 11031];
const NRV_GRACE_SECS: f32 = 0.251;
const NRV_GRAVITY: f32 = -9.8;

static NRV_PLAYER_CHR: AtomicUsize = AtomicUsize::new(0);
static NRV_PLAYER_PHYS: AtomicUsize = AtomicUsize::new(0);
static NRV_PENDING: AtomicI32 = AtomicI32::new(-1);

struct NrvState {
    row: Option<i32>,
    fall: Option<(f32, f32, f32, f32)>,
    v: [f32; 3],
    grace: f32,
    frames: u32,
    dt: f32,
    lifted: bool,
}

static NRV_STATE: Mutex<NrvState> =
    Mutex::new(NrvState { row: None, fall: None, v: [0.0; 3], grace: 0.0, frames: 0, dt: 0.0, lifted: false });

/// HKS trace markers (B34; ids below 2^24 since B36, HKS numbers are float32): the Nightfarer script adds these SpEffects at its derivation branches; the DLL logs
/// and removes them. 1 = ExecJump in the 700511 window, 2 = hookshot jump fired, 3 = ExecFallStart during the
/// hookshot move, 4 = hookshot fall jump fired.
const NF_HKS_TRACE_SP: [i32; 4] = [884091, 884092, 884093, 884094];
static NF_HKS_TRACE_LAST: Mutex<[Option<Instant>; 4]> = Mutex::new([None; 4]);
/// B57: the Undertaker core (Module/Nightfarer.lua NF_UtEnd / NF_UtTick) posts its trance end reasons on the same markers.
const NF_UNDERTAKER_ROLE_SP: i32 = 880900;
const NF_UNDERTAKER_TRACE_LABELS: [&str; 4] = [
    "undertaker trance end: clock (DLL buff ended / fallback timer)",
    "undertaker trance end: HP 0 or DLL refused",
    "undertaker trance row lost (re-applied, or end after the retries)",
    "undertaker trance end: skill held again",
];

fn log_hks_traces(world_chr_man: &mut WorldChrMan) {
    let Some(player) = world_chr_man.main_player.as_mut() else { return };
    let Ok(mut last) = NF_HKS_TRACE_LAST.lock() else { return };
    let now = Instant::now();
    let undertaker = chr_has_speffect(&player.chr_ins, NF_UNDERTAKER_ROLE_SP);
    for (i, sp) in NF_HKS_TRACE_SP.iter().enumerate() {
        if chr_has_speffect(&player.chr_ins, *sp) {
            if undertaker {
                log_line(format!(
                    "[nightfarer] {} ({sp}, frame {})",
                    NF_UNDERTAKER_TRACE_LABELS[i],
                    crate::nightfarer_input::frame()
                ));
            } else if last[i].is_none_or(|t| (now - t).as_secs_f32() > 0.5) {
                log_line(format!("[nightfarer] HKS trace {} ({sp})", i + 1));
            }
            last[i] = Some(now);
            player.chr_ins.remove_speffect(*sp);
        }
    }
}

/// Diagnostic (B35): air pile bunker 605000 timeline. Logs play time whenever the landing inputs of the NR
/// script change (SpEffect 98 from 1.4 s, 102060 until 1.433 s, 140 until 0.333 s, ground flag +0x92), and the
/// animation that follows. NR lands into 605200 only when 98 is up, 140 is down and the character is landed.
static NF_AIRULT_DIAG: Mutex<Option<(i32, u8)>> = Mutex::new(None);

fn log_air_ult_timeline(player: &PlayerIns) {
    let time_act = player.chr_ins.modules.as_ref().time_act.as_ref();
    let cur = &time_act.anim_queue[(time_act.read_idx as usize) % time_act.anim_queue.len()];
    let Ok(mut last) = NF_AIRULT_DIAG.lock() else { return };
    if cur.anim_id % 1_000_000 != 605_000 {
        if let Some((id, _)) = last.take() {
            log_line(format!("[nightfarer] air ult {id} -> next anim {}", cur.anim_id));
        }
        return;
    }
    let phys = player.chr_ins.modules.as_ref().physics.as_ref() as *const _ as usize;
    let grounded = nrv_read::<u8>(phys + 0x92) != 0;
    let bits = u8::from(chr_has_speffect(&player.chr_ins, 98))
        | u8::from(chr_has_speffect(&player.chr_ins, 102060)) << 1
        | u8::from(chr_has_speffect(&player.chr_ins, 140)) << 2
        | u8::from(grounded) << 3;
    if last.is_none_or(|(_, b)| b != bits) {
        log_line(format!(
            "[nightfarer] air ult t={:.3}: sp98 {} sp102060 {} sp140 {} grounded {}",
            cur.play_time, bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0
        ));
    }
    *last = Some((cur.anim_id, bits));
}

/// Position write hook (camera-directed position site, rbx = physics module, xmm0 = next position): while a
/// 530 row pushes upward, keep the vertical step. On the ground ER's character proxy drops the upward
/// velocity, so an impulse fired while grounded (11001 recoil at 0.767 s after the dive lands) never lifted
/// off (B33 log: grounded the whole 0.25 s grace).
fn apply_nr_velocity_position(regs: *mut ilhook::x64::Registers) {
    let physics = unsafe { (*regs).rbx as usize };
    if physics == 0 || physics != NRV_PLAYER_PHYS.load(Ordering::Relaxed) {
        return;
    }
    let Ok(mut st) = NRV_STATE.lock() else { return };
    if st.row.is_none() || st.v[1] <= 0.0 || st.dt <= 0.0 {
        return;
    }
    let old_y = unsafe { read_f32(physics + CAMERA_DIRECTED_POSITION_OFFSET + 0x4) };
    let next_y = xmm_f32(unsafe { (*regs).xmm0 }, 1);
    let want = old_y + st.v[1] * st.dt;
    if old_y.is_finite() && next_y.is_finite() && want > next_y {
        unsafe { (*regs).xmm0 = set_xmm_f32((*regs).xmm0, 1, want) };
        if !st.lifted {
            st.lifted = true;
            log_line(format!("[nightfarer] NR velocity row {}: vertical step kept (proxy {:.3} -> {:.3})", st.row.unwrap_or(-1), next_y - old_y, want - old_y));
        }
    }
}

fn install_nr_velocity(install: &dyn Fn(usize, &[u8], &str, Box<dyn Fn(*mut ilhook::x64::Registers) + Send + Sync>)) {
    install(NRV_EVENT_HOOK_RVA, &NRV_EVENT_HOOK_BYTES, "NR event 530 capture", Box::new(nrv_event_hook));
    install(NRV_VELOCITY_HOOK_RVA, &NRV_VELOCITY_HOOK_BYTES, "NR event 530 velocity", Box::new(nrv_velocity_hook));
}

/// Per frame (pre-behavior): which ChrIns / physics module is the local player.
fn publish_nr_velocity_player(player: &PlayerIns) {
    NRV_PLAYER_CHR.store(&player.chr_ins as *const ChrIns as usize, Ordering::Relaxed);
    let phys = player.chr_ins.modules.as_ref().physics.as_ref() as *const _ as usize;
    NRV_PLAYER_PHYS.store(phys, Ordering::Relaxed);
}

fn nrv_read<T: Copy>(addr: usize) -> T {
    unsafe { std::ptr::read_unaligned(addr as *const T) }
}

/// E1, instant-event dispatch 0x42e780: rcx = event owner ([rcx+0x18] = ChrIns), rdx = event
/// ([rdx] type, [rdx+8] -> payload, byte [rdx+0x18] = first frame).
fn nrv_event_hook(regs: *mut ilhook::x64::Registers) {
    let r = unsafe { &*regs };
    let ev = r.rdx as usize;
    if ev == 0 || r.rcx == 0 {
        return;
    }
    let kind = nrv_read::<u32>(ev);
    // 719 is dispatched every frame of its window; 530 acts on the first frame only
    // 1026/1027: Undertaker BlinkStake target pick / flight window (nr_blinkstake.rs), kept raw by the TAE map
    let blinkstake = kind == 1026 || kind == 1027;
    if kind != 719 && !blinkstake && (kind != 530 || nrv_read::<u8>(ev + 0x18) == 0) {
        return;
    }
    let chr: usize = nrv_read(r.rcx as usize + 0x18);
    if chr == 0 || chr != NRV_PLAYER_CHR.load(Ordering::Relaxed) {
        return;
    }
    if blinkstake {
        blinkstake_event(kind, nrv_read::<u8>(ev + 0x18) != 0);
        return;
    }
    let payload: usize = nrv_read(ev + 8);
    if payload == 0 {
        return;
    }
    if kind == 719 {
        note_hero_719(payload);
        return;
    }
    let row: i32 = nrv_read(payload);
    if NRV_ROW_WHITELIST.contains(&row) {
        NRV_PENDING.store(row, Ordering::Relaxed);
    }
}

fn nrv_quat_rotate(q: (f32, f32, f32, f32), v: [f32; 3]) -> [f32; 3] {
    // v' = q v q*, q = (x, y, z, w)
    let (qx, qy, qz, qw) = q;
    let t = [2.0 * (qy * v[2] - qz * v[1]), 2.0 * (qz * v[0] - qx * v[2]), 2.0 * (qx * v[1] - qy * v[0])];
    [
        v[0] + qw * t[0] + (qy * t[2] - qz * t[1]),
        v[1] + qw * t[1] + (qz * t[0] - qx * t[2]),
        v[2] + qw * t[2] + (qx * t[1] - qy * t[0]),
    ]
}

/// Yaw-only part of an orientation: the local right axis is unaffected by pitch, so its heading gives the yaw.
fn nrv_yaw_only(q: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let right = nrv_quat_rotate(q, [1.0, 0.0, 0.0]);
    let yaw = (-right[2]).atan2(right[0]);
    if !yaw.is_finite() {
        return (0.0, 0.0, 0.0, 1.0);
    }
    let (s, c) = (yaw * 0.5).sin_cos();
    (0.0, s, 0.0, c)
}

/// E2, velocity step 0x467360 at 0x46779e: rdi = physics module, [rsi+8] = dt, [rsp+0x50] = velocity
/// (after gravity) that the next instruction loads into xmm7 and writes to the Havok proxy.
fn nrv_velocity_hook(regs: *mut ilhook::x64::Registers) {
    let r = unsafe { &*regs };
    let phys = r.rdi as usize;
    if phys == 0 || phys != NRV_PLAYER_PHYS.load(Ordering::Relaxed) || r.rsi == 0 {
        return;
    }
    let pending = NRV_PENDING.swap(-1, Ordering::Relaxed);
    let Ok(mut st) = NRV_STATE.lock() else { return };
    if pending < 0 && st.row.is_none() {
        return;
    }
    let dt: f32 = nrv_read(r.rsi as usize + 8);
    if !dt.is_finite() || dt <= 0.0 || dt > 0.25 {
        return;
    }
    st.dt = dt;
    let vel = (r.rsp as usize + 0x50) as *mut f32;
    let native = [unsafe { *vel }, unsafe { *vel.add(1) }, unsafe { *vel.add(2) }];
    let grounded = nrv_read::<u8>(phys + 0x92) != 0;
    let falling = nrv_read::<u8>(phys + 0x1D0) != 0;
    let suspended = nrv_read::<u8>(phys + 0x1D2) != 0;
    let gmult: f32 = nrv_read(phys + 0x1CC);
    let gmult = if gmult.is_finite() { gmult } else { 1.0 };

    // advance the owned velocity by this frame (ER readback decay + gravity, then FallControl)
    let mut v = native;
    if st.row.is_some() {
        st.grace -= dt;
        if grounded && st.grace <= 0.0 && pending < 0 {
            log_line(format!("[nightfarer] NR velocity row {} ended on landing after {} frames", st.row.unwrap_or(-1), st.frames));
            st.row = None;
            st.fall = None;
            return;
        }
        v = st.v;
        let decay = 0.95f32.powf(30.0 * dt);
        v[0] *= decay;
        v[2] *= decay;
        v[1] += NRV_GRAVITY * gmult * dt;
        if let Some((drag, v_accel, _stick_accel, _stick_max)) = st.fall.filter(|_| falling) {
            let h = (v[0] * v[0] + v[2] * v[2]).sqrt();
            if h > 1e-4 {
                let k = (h + drag * dt).max(0.0) / h;
                v[0] *= k;
                v[2] *= k;
            }
            v[1] += v_accel * dt;
        }
    }

    // a new 530 request: one impulse, then this row's FallControl
    if pending >= 0 && !suspended {
        if let Some(&(_, h_scale, v_scale, h_change, v_change, angle, to_target, fall_id)) =
            NR_VELOCITY_ROWS.iter().find(|row| row.0 == pending)
        {
            let module = unsafe { &*(phys as *const eldenring::cs::CSChrPhysicsModule) };
            let q = module.orientation;
            let (s, c) = (angle.to_radians() * 0.5).sin_cos();
            let local = nrv_quat_rotate((0.0, s, 0.0, c), [0.0, v_change, -h_change]);
            // NR takes only the yaw (Euler Y) of the phys+0x50 orientation (0x3ceb20 -> 0x465720). The full
            // quaternion carries the dive pose's pitch and tipped 11011 (straight down) backwards (B41).
            let world = nrv_quat_rotate(nrv_yaw_only((q.0, q.1, q.2, q.3)), local);
            let before = v;
            v = [v[0] * h_scale + world[0], v[1] * v_scale + world[1], v[2] * h_scale + world[2]];
            st.row = Some(pending);
            st.fall = NR_FALL_CONTROL_ROWS.iter().find(|f| f.0 == fall_id).map(|f| (f.1, f.2, f.3, f.4));
            st.frames = 0;
            st.lifted = false;
            if grounded {
                st.grace = NRV_GRACE_SECS;
            }
            let flags = (nrv_read::<u8>(phys + 0x40A), nrv_read::<u8>(phys + 0x40B));
            log_line(format!(
                "[nightfarer] NR velocity row {pending}: v ({:.2},{:.2},{:.2}) -> ({:.2},{:.2},{:.2}), impulse world ({:.2},{:.2},{:.2}), fall control {fall_id}, grounded {grounded}, falling {falling}, gravity x{gmult:.2}, root-motion air flags {flags:?}{}",
                before[0], before[1], before[2], v[0], v[1], v[2], world[0], world[1], world[2],
                if to_target != 0 { ", to-target row (not emulated)" } else { "" }
            ));
        }
    }
    if st.row.is_none() {
        return;
    }
    v[1] = v[1].clamp(-50.0, 50.0);
    st.v = v;
    st.frames = st.frames.saturating_add(1);
    unsafe {
        *vel = v[0];
        *vel.add(1) = v[1];
        *vel.add(2) = v[2];
    }
}

#[cfg(test)]
mod nr_velocity_yaw_tests {
    use super::*;

    fn quat_mul(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
        let (ax, ay, az, aw) = a;
        let (bx, by, bz, bw) = b;
        (
            aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz,
        )
    }

    #[test]
    fn yaw_only_drops_pitch() {
        let yaw = 0.7f32;
        let pitch = 1.43f32; // ~82 degrees, the dive pose
        let qy = (0.0, (yaw * 0.5).sin(), 0.0, (yaw * 0.5).cos());
        let qx = ((pitch * 0.5).sin(), 0.0, 0.0, (pitch * 0.5).cos());
        let only = nrv_yaw_only(quat_mul(qy, qx));
        assert!((only.1 - qy.1).abs() < 1e-5 && (only.3 - qy.3).abs() < 1e-5);
        let down = nrv_quat_rotate(only, [0.0, -30.0, 0.0]);
        assert!(down[0].abs() < 1e-4 && down[2].abs() < 1e-4);
    }
}
