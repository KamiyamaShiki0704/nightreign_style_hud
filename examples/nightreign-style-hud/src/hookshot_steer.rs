// Wylder hookshot steering (Transplantation feat-nr-nightfarers-to-er).
//
// NR's FookShotMove/AirFookShotMove animations carry ~17.8 m of forward root motion; the NR engine
// aims that motion at the hook point. Here, while the hookshot movement window is active (883128)
// and the movement-stop detector has a destination, the camera-directed position hook rewrites the
// per-frame displacement so it points at the destination. The step length stays the animation's
// own displacement (NR pacing); the character stops `stop` metres short of the destination and the
// existing detector then emits 883129. On the first steered frames the character is yawed to face
// the destination (the native displacement direction is the current facing; if a correction makes
// the error grow, the rotation sign is flipped once).
//
// B88 (user 2026-12-06: hooking a wall or a large enemy lifted Wylder into the air; NR only slides along the ground):
// the ground move (500010) steers in the horizontal plane only. The step is the animation's horizontal displacement and
// the vertical step stays the native one (gravity, slopes, steps), the same horizontal measure NR's env 411 stop uses.
// The air move (505010) keeps the 3-D steering.

#[derive(Clone, Copy, Debug)]
struct HookshotSteer {
    physics: usize,
    dest: [f32; 3],
    stop: f32,
    /// Ground hookshot move: aim and pace in the horizontal plane, keep the native vertical step.
    planar: bool,
}

struct HookshotTurn {
    active: bool,
    sign: f32,
    last_err: f32,
    flipped: bool,
    frames: u32,
}

static HOOKSHOT_STEER: Mutex<Option<HookshotSteer>> = Mutex::new(None);
static HOOKSHOT_TURN: Mutex<HookshotTurn> =
    Mutex::new(HookshotTurn { active: false, sign: 1.0, last_err: 0.0, flipped: false, frames: 0 });

const HOOKSHOT_STOP_ENEMY: f32 = 1.0;
const HOOKSHOT_STOP_POINT: f32 = 0.25;
const HOOKSHOT_MAX_STEP: f32 = 2.0;
const HOOKSHOT_TURN_EPSILON: f32 = 0.04;
/// The sign test only runs on the first steered frames and only after a large correction: a wrong sign
/// doubles the error (|err| ~ 2 x last), a right one removes it. Player turning (stick / lock-on) also moves
/// the error, and an unconditional test flipped the sign mid-flight into a feedback spin (user 2026-11-18);
/// the move window now also carries JT7 Disable Turning (NR 708 window).
const HOOKSHOT_FLIP_MIN_ERR: f32 = 0.3;
const HOOKSHOT_FLIP_FRAMES: u32 = 6;

fn set_hookshot_steer(steer: Option<HookshotSteer>) {
    if let Ok(mut current) = HOOKSHOT_STEER.lock() {
        *current = steer;
    }
    if steer.is_none() {
        if let Ok(mut turn) = HOOKSHOT_TURN.lock() {
            *turn = HookshotTurn { active: false, sign: 1.0, last_err: 0.0, flipped: false, frames: 0 };
        }
    }
}

fn hookshot_steer_for(physics: usize, destination: HavokPosition, enemy: bool, planar: bool) -> HookshotSteer {
    HookshotSteer {
        physics,
        dest: [destination.0, destination.1, destination.2],
        stop: if enemy { HOOKSHOT_STOP_ENEMY } else { HOOKSHOT_STOP_POINT },
        planar,
    }
}

/// NR FookShotMove (ground) animation; AirFookShotMove is 505010.
const HOOKSHOT_GROUND_MOVE_ANIM: i32 = 500010;

/// Next position of one steered frame. `native` is the animation's own displacement this frame.
fn hookshot_steer_step(old: [f32; 3], native: [f32; 3], dest: [f32; 3], stop: f32, planar: bool) -> [f32; 3] {
    if planar {
        let d = [dest[0] - old[0], dest[2] - old[2]];
        let dist = (d[0] * d[0] + d[1] * d[1]).sqrt();
        let step = (native[0] * native[0] + native[2] * native[2]).sqrt();
        let remaining = dist - stop;
        if !dist.is_finite() || dist < 1e-4 || remaining <= 0.0 || step < 1e-4 {
            return [old[0], old[1] + native[1], old[2]];
        }
        let mv = step.min(remaining) / dist;
        return [old[0] + d[0] * mv, old[1] + native[1], old[2] + d[1] * mv];
    }
    let d = [dest[0] - old[0], dest[1] - old[1], dest[2] - old[2]];
    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let step = (native[0] * native[0] + native[1] * native[1] + native[2] * native[2]).sqrt();
    let remaining = dist - stop;
    if remaining <= 0.0 || step < 1e-4 {
        return old;
    }
    let mv = step.min(remaining) / dist;
    [old[0] + d[0] * mv, old[1] + d[1] * mv, old[2] + d[2] * mv]
}

fn wrap_angle(a: f32) -> f32 {
    let mut a = a;
    while a > std::f32::consts::PI {
        a -= std::f32::consts::TAU;
    }
    while a < -std::f32::consts::PI {
        a += std::f32::consts::TAU;
    }
    a
}

/// Rotate the character about world +Y by `angle` radians (orientation and its interpolation target).
unsafe fn rotate_physics_yaw(physics: usize, angle: f32) {
    let module = unsafe { &mut *(physics as *mut eldenring::cs::CSChrPhysicsModule) };
    let (s, c) = (angle * 0.5).sin_cos();
    let rotate = |q: eldenring::rotation::Quaternion| {
        // q_yaw * q, with q_yaw = (0, s, 0, c) in (x, y, z, w)
        let (x, y, z, w) = (q.0, q.1, q.2, q.3);
        eldenring::rotation::Quaternion(c * x + s * z, c * y + s * w, c * z - s * x, c * w - s * y)
    };
    module.orientation = rotate(module.orientation);
    module.interpolated_orientation = rotate(module.interpolated_orientation);
}

/// Returns true when the hookshot handled this position write.
fn apply_hookshot_steering(regs: *mut ilhook::x64::Registers) -> bool {
    let steer = match HOOKSHOT_STEER.lock() {
        Ok(s) => *s,
        Err(_) => return false,
    };
    let Some(steer) = steer else { return false };
    let physics = unsafe { (*regs).rbx as usize };
    if physics == 0 || physics != steer.physics {
        return false;
    }
    if std::mem::offset_of!(eldenring::cs::CSChrPhysicsModule, position) != CAMERA_DIRECTED_POSITION_OFFSET {
        return false;
    }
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
    let step = (native[0] * native[0] + native[1] * native[1] + native[2] * native[2]).sqrt();
    if old.iter().chain(next.iter()).any(|v| !v.is_finite()) || !step.is_finite() || step > HOOKSHOT_MAX_STEP {
        return false;
    }
    let d = [steer.dest[0] - old[0], steer.dest[1] - old[1], steer.dest[2] - old[2]];
    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if !dist.is_finite() || dist < 1e-4 {
        return false;
    }

    // face the destination (horizontal)
    let native_h = (native[0] * native[0] + native[2] * native[2]).sqrt();
    let desired_h = (d[0] * d[0] + d[2] * d[2]).sqrt();
    if native_h > 1e-3 && desired_h > 0.05 {
        let err = wrap_angle(d[0].atan2(d[2]) - native[0].atan2(native[2]));
        if let Ok(mut turn) = HOOKSHOT_TURN.lock() {
            if turn.active
                && !turn.flipped
                && turn.frames < HOOKSHOT_FLIP_FRAMES
                && turn.last_err.abs() > HOOKSHOT_FLIP_MIN_ERR
                && err.abs() > turn.last_err.abs() * 1.5
            {
                turn.sign = -turn.sign;
                turn.flipped = true;
                log_line(format!("[nightfarer] hookshot steer: yaw sign flipped (error {:.2} -> {:.2} rad)", turn.last_err, err));
            }
            turn.frames = turn.frames.saturating_add(1);
            if err.abs() > HOOKSHOT_TURN_EPSILON {
                unsafe { rotate_physics_yaw(physics, turn.sign * err) };
            }
            turn.active = true;
            turn.last_err = err;
        }
    }

    let new = hookshot_steer_step(old, native, steer.dest, steer.stop, steer.planar);
    unsafe {
        (*regs).xmm0 = set_xmm_f32((*regs).xmm0, 0, new[0]);
        (*regs).xmm0 = set_xmm_f32((*regs).xmm0, 1, new[1]);
        (*regs).xmm0 = set_xmm_f32((*regs).xmm0, 2, new[2]);
    }
    true
}

#[cfg(test)]
mod hookshot_steer_tests {
    use super::hookshot_steer_step;

    #[test]
    fn b88_ground_move_slides_horizontally_toward_a_high_point() {
        // wall point 6 m up and 10 m ahead; the animation steps 0.5 m forward and 0.02 m down this frame
        let next = hookshot_steer_step([0.0, 0.0, 0.0], [0.0, -0.02, 0.5], [0.0, 6.0, 10.0], 0.25, true);
        assert!((next[1] - -0.02).abs() < 1e-6, "vertical step stays native: {next:?}");
        assert!((next[2] - 0.5).abs() < 1e-6 && next[0].abs() < 1e-6, "horizontal pace is the animation's: {next:?}");
        // turned toward a point to the side: same horizontal length
        let side = hookshot_steer_step([0.0, 0.0, 0.0], [0.0, 0.0, 0.5], [10.0, 6.0, 0.0], 0.25, true);
        assert!((side[0] - 0.5).abs() < 1e-6 && side[1].abs() < 1e-6);
        // inside the stop distance horizontally: no horizontal move, gravity still applies
        let stopped = hookshot_steer_step([0.0, 3.0, 0.0], [0.0, -0.1, 0.5], [0.0, 9.0, 0.2], 0.25, true);
        assert_eq!(stopped, [0.0, 2.9, 0.0]);
    }

    #[test]
    fn air_move_keeps_the_3d_steering() {
        let next = hookshot_steer_step([0.0, 0.0, 0.0], [0.0, 0.0, 0.5], [0.0, 6.0, 8.0], 0.25, false);
        assert!((next[1] - 0.3).abs() < 1e-5 && (next[2] - 0.4).abs() < 1e-5, "{next:?}");
    }
}
