// Nightreign wall jump / ledge climb engine inputs for the local player (Transplantation feat-nr-nightfarers-to-er, B92,
// user 2026-12-08: wall jump back to NR's own logic). Static RE: Saved/mod-probe/feat-nr-nightfarers-to-er/
// 20261208-walljump-re/README.md.
//
// NR keeps this in two engine classes ER 2.7.2.0 lacks (CS::CSChrWallEdgeLandingModule, CS::CSChrModelPosEasingWall-
// EdgeLanding). The HKS (GA Module/Nightfarer.lua, core-walljump) polls them through player markers set here:
//   env 710 (wall cast 0/1/2/3)  -> 884120 low / 884121 middle / 884122 high
//   env 711 (climb easing done)  -> 884123
//   ContactWallAngle (hkb var)   -> 884124 front / 884125 back / 884126 left / 884127 right
// NR's shape casts (spheres, the character capsule) become ray fans here: ER's CSPhysWorld only exposes a ray cast.
// Climb: NR act 4011 latches the result; JumpTable 153 (Climb_*_Start 0-1.033 s) warps the physics onto the ledge point
// and eases the MODEL from an offset to 0 over T = clamp(dist / v, 0, 0.9) * event length. Without the model easing
// class the physics position itself is eased from the same offset (same picture, collision overridden for T).
// act 4010 is not handled by NR (no-op) and TAE 951 only moves a camera/lock reference (dummy 400): neither is needed.

const WJ_SP_GATE: i32 = 165015; // GA wall jump switch (the HKS keeps the same gate)
const WJ_SP_CAST: [i32; 3] = [884120, 884121, 884122];
const WJ_SP_CLIMB_TOP: i32 = 884123;
const WJ_SP_WALL: [i32; 4] = [884124, 884125, 884126, 884127]; // front, back, left, right
/// ER physics module byte read by env 2012 IsHitWall (NR +0x2C0, ER +0x2B0; RE item 4).
const WJ_PHYS_HIT_WALL: usize = 0x2B0;

/// NR .data 0x398c6e0..: per level (up clearance, down probe, band low/high vs B.y, wall probe drop, wall reach,
/// side lane forward factor).
const WJ_LEVELS: [(f32, f32, f32, f32, f32, f32, f32); 3] = [
    (0.2, 0.4, -0.2, 0.2, 0.1, 0.4, 0.7),
    (0.8, 0.6, 0.2, 0.8, 0.25, 0.4, 0.7),
    (2.0, 1.2, 0.8, 2.0, 0.6, 0.45, 0.65),
];
const WJ_FORWARD_LEN: f32 = 1.31;
const WJ_MIN_CLEAR: f32 = 0.6;
const WJ_SAMPLE_START: f32 = 0.5;
const WJ_SAMPLE_STEP: f32 = 0.1;
const WJ_LANE_OFFSET: f32 = 0.4;
/// Slope limit stand-in for NR phys+0x328 (height change per 0.1 m between neighbouring samples).
const WJ_MAX_STEP_RISE: f32 = 0.12;
/// NR PlayerCommonParam +0x150/+0x154/+0x158 row 0: easing speed low / middle / high.
const WJ_EASE_SPEED: [f32; 3] = [2.7, 20.0, 23.0];
/// Model start offsets (x right, y up, z forward) low / middle / high.
const WJ_EASE_OFFSET: [(f32, f32); 3] = [(0.0, 0.0), (-1.285, -0.5), (-1.435, -0.5)];
const WJ_JT153_LEN: f32 = 1.0333333;
const WJ_CLIMB_ANIMS: [i32; 3] = [202490, 202480, 202470]; // low, middle, high Climb_*_Start
const WJ_CLIMB_FAMILY: std::ops::RangeInclusive<i32> = 202470..=202491;
const WJ_RESULT_KEEP_SECS: f32 = 0.35;
const WJ_CONTACT_REACH: f32 = 0.45;
/// Ray filters tried until the map filter is learned from ground probes (NR uses filter 0x15 for every query).
const WJ_FILTERS: [u32; 10] = [0x15, 0, 1, 2, 4, 8, 16, 32, 64, 128];
const WJ_LEARN_FRAMES: u32 = 12;

#[derive(Clone, Copy)]
struct WjClimb {
    level: usize,
    landing: [f32; 3],
    offset: [f32; 3],
    /// B93g: position at the climb start (the path eases from here, not from landing + offset)
    from: [f32; 3],
    total: f32,
    start: Instant,
    anim: i32,
    /// B93f: easing finished (the position is left to the engine from then on)
    done: bool,
    /// B93t: root moved from the hanging point to the landing (first frame after Climb_*_Start)
    lifted: bool,
}

/// B93p: ER CSChrPhysicsModule position set (0x45ff50: +0x70/+0x80 = pos, word +0x90 = 0x0101, byte +0x1DE = 1), the
/// same as NR's warp 0x467af0 minus the orientation. B92-B93o wrote +0x70/+0x80/+0x90 only (no +0x91/+0x1DE): the
/// proxy pulled the old position back for a frame (user 2026-12-08: the high climb flashed back before going up).
const WJ_SET_POSITION_RVA: usize = 0x45ff50;
const WJ_SET_POSITION_BYTES: [u8; 7] = [0x0f, 0x28, 0x02, 0x0f, 0x11, 0x41, 0x70];

#[repr(C, align(16))]
struct WjPos([f32; 4]);

fn wj_set_position(physics: usize, p: [f32; 3]) -> bool {
    let site = Program::current().image().as_ptr() as usize + WJ_SET_POSITION_RVA;
    let ok = unsafe { std::slice::from_raw_parts(site as *const u8, WJ_SET_POSITION_BYTES.len()) } == WJ_SET_POSITION_BYTES;
    if !ok || physics == 0 {
        return false;
    }
    let pos = WjPos([p[0], p[1], p[2], 0.0]);
    let f: extern "C" fn(usize, *const WjPos) = unsafe { std::mem::transmute(site) };
    f(physics, &pos);
    true
}

struct WjState {
    /// B93n: latest result per level (landing, facing at the cast, time). B92-B93m kept only the last result and dropped
    /// the climb when its level differed: rising past a ledge flips middle -> low between the HKS read and the climb
    /// start (B93m log: 202480 started with the last cast at level 1, no ease, the jump kept flying).
    last: [Option<([f32; 3], [f32; 3], Instant)>; 3],
    climb: Option<WjClimb>,
    prev_anim: i32,
    filter_hits: [u32; 10],
    self_hits: [u32; 10],
    learn_frames: u32,
    mask: u16,
    logged_filters: bool,
    diag_bits: u8,
    why_at: Option<Instant>,
    cost_max_us: u128,
    cost_at: Option<Instant>,
}

static WJ_STATE: Mutex<WjState> = Mutex::new(WjState {
    last: [None; 3],
    climb: None,
    prev_anim: -1,
    filter_hits: [0; 10],
    self_hits: [0; 10],
    learn_frames: 0,
    mask: 0,
    logged_filters: false,
    diag_bits: 0xff,
    why_at: None,
    cost_max_us: 0,
    cost_at: None,
});

fn wj_add(a: [f32; 3], b: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

/// Horizontal forward of the physics orientation (quaternion x, y, z, w). B93f: the character faces model -Z (NR/ER
/// forward jumps a000_202010/202020 move the root along -Z; B93e log: the wall the player ran into was always at 180
/// degrees from +Z), so forward = q·(0,0,-1).
fn wj_forward(q: eldenring::rotation::Quaternion) -> [f32; 3] {
    let (x, y, z, w) = (q.0, q.1, q.2, q.3);
    let fx = -2.0 * (x * z + w * y);
    let fz = -(1.0 - 2.0 * (x * x + y * y));
    let n = (fx * fx + fz * fz).sqrt();
    if n < 1e-4 { [0.0, 0.0, -1.0] } else { [fx / n, 0.0, fz / n] }
}

/// Right of a horizontal forward: model forward -Z, right -X (NR a000_202013, the right jump, moves along -X).
fn wj_right(f: [f32; 3]) -> [f32; 3] {
    [f[2], 0.0, -f[0]]
}

/// NR easing time: clamp(distance / speed, 0, 0.9) * JumpTable 153 length.
fn wj_ease_time(level: usize, dist: f32) -> f32 {
    (dist / WJ_EASE_SPEED[level - 1]).clamp(0.0, 0.9) * WJ_JT153_LEN
}

#[allow(dead_code)]
/// NR ContactWallAngle buckets (+-45 / +-135): 0 front, 1 back, 2 left (negative), 3 right (positive).
fn wj_wall_bucket(angle_deg: f32) -> usize {
    if angle_deg > -45.0 && angle_deg < 45.0 {
        0
    } else if angle_deg > 135.0 || angle_deg < -135.0 {
        1
    } else if angle_deg < 0.0 {
        2
    } else {
        3
    }
}

struct WjCaster<'a> {
    havok: &'a eldenring::cs::CSHavokMan,
    player: &'a PlayerIns,
    mask: u16,
    /// own capsule: feet position, height, radius (B93d: rays leave it before casting)
    body: ([f32; 3], f32, f32),
}

/// Distance from `p` to the capsule axis (feet `c`, height `h`, radius `r`).
fn wj_axis_dist(p: [f32; 3], c: [f32; 3], h: f32, r: f32) -> f32 {
    let y = p[1].clamp(c[1] + r, c[1] + (h - r).max(r));
    ((p[0] - c[0]).powi(2) + (p[1] - y).powi(2) + (p[2] - c[2]).powi(2)).sqrt()
}

impl<'a> WjCaster<'a> {
    /// B93d2: for rays toward a wall the player touches (at about r from the axis): leave only the inner part of the
    /// capsule, so the start is not already inside that wall; hits within 5 cm (own capsule) are dropped.
    fn near(&self) -> WjCaster<'a> {
        let (c, h, r) = self.body;
        WjCaster { havok: self.havok, player: self.player, mask: self.mask, body: (c, h, (r - 0.2).max(0.0)) }
    }

    fn ray_near(&self, o: [f32; 3], dir: [f32; 3], len: f32) -> Option<([f32; 3], f32)> {
        self.near().ray(o, dir, len).filter(|(_, d)| *d > 0.05)
    }

    /// Nearest hit along `dir * len` over the map filters: (point, distance from `o`).
    /// B93d (user 2026-12-08, climb never detected): a ray starting inside the player's own capsule reports the capsule
    /// itself (the Scholar line-of-sight code drops hits nearer than 0.65 m for the same reason), so the ray starts where
    /// it leaves the capsule (+2 cm) and the skipped part counts in the distance.
    fn ray(&self, o: [f32; 3], dir: [f32; 3], len: f32) -> Option<([f32; 3], f32)> {
        let (c, h, r) = self.body;
        let mut skip = 0.0f32;
        while skip < len && wj_axis_dist(wj_add(o, dir, skip), c, h, r) < r + 0.02 {
            skip += 0.02;
        }
        if skip >= len {
            return None;
        }
        let o = wj_add(o, dir, skip);
        let len = len - skip;
        let origin = HavokPosition(o[0], o[1], o[2], 0.0);
        let delta = PositionDelta(dir[0] * len, dir[1] * len, dir[2] * len);
        let mut best: Option<([f32; 3], f32)> = None;
        for (i, filter) in WJ_FILTERS.iter().enumerate() {
            if self.mask & (1 << i) == 0 {
                continue;
            }
            if let Some(hit) = self.havok.phys_world.as_ref().cast_ray(*filter, &origin, delta, self.player) {
                let d = distance_havok(origin, hit);
                if d.is_finite() && best.is_none_or(|(_, b)| d < b) {
                    best = Some(([hit.0, hit.1, hit.2], d));
                }
            }
        }
        best.map(|(p, d)| (p, d + skip))
    }

    /// One NR level of one lane: a up clearance, b forward room, c ledge probes, d wall under the ledge.
    fn level(&self, b: [f32; 3], f: [f32; 3], h: f32, r: f32, level: usize, side: bool) -> Result<[f32; 3], String> {
        let (hup, ldown, lo, hi, drop, reach, side_factor) = WJ_LEVELS[level - 1];
        let up = [0.0, 1.0, 0.0];
        // a. nothing directly above (NR: sphere 0.7 r swept up Hup)
        if let Some((_, d)) = self.ray(b, up, hup + 0.7 * r).or_else(|| self.ray(wj_add(b, f, 0.7 * r), up, hup + 0.7 * r)) {
            return Err(format!("above {d:.2}"));
        }
        // b. room for the capsule (bottom sphere at T) ahead
        let t = wj_add(b, up, hup);
        let len = WJ_FORWARD_LEN * if side { side_factor } else { 1.0 };
        let body = (h - 2.0 * r).max(0.0);
        let mut clear = len;
        for k in [0.0, 0.5, 1.0] {
            if let Some((_, d)) = self.ray(wj_add(t, up, body * k), f, len + r) {
                clear = clear.min(d - r);
            }
        }
        if clear < WJ_MIN_CLEAR {
            return Err(format!("front {clear:.2}"));
        }
        // c. first probe point with ground inside this level's band (NR: sphere r swept down Ldown)
        let mut d = WJ_SAMPLE_START;
        let mut seen = String::new();
        while d <= clear + 1e-4 {
            let p = wj_add(t, f, d);
            if let Some((hit, _)) = self.ray(p, [0.0, -1.0, 0.0], ldown + r) {
                // B93c: NR's band is on the swept sphere's centre (ground + r), not on the ground point
                let rel = hit[1] + r - b[1];
                if seen.len() < 40 {
                    seen.push_str(&format!(" {rel:.2}"));
                }
                if rel >= lo && rel <= hi {
                    let flat = self
                        .ray(wj_add(p, f, WJ_SAMPLE_STEP), [0.0, -1.0, 0.0], ldown + r + WJ_MAX_STEP_RISE)
                        .is_some_and(|(n, _)| (n[1] - hit[1]).abs() <= WJ_MAX_STEP_RISE);
                    if flat {
                        // d. a wall just under the ledge: the landing point at most `reach` past it; no wall hit -> NR
                        // keeps the sample as it is (README 2.3 step 5)
                        let probe = [b[0], hit[1] - drop, b[2]];
                        return match self.ray_near(probe, f, d + reach) {
                            Some((_, w)) if d - w > reach => Err(format!("wall {w:.2} at {d:.2}")),
                            _ => Ok(hit),
                        };
                    }
                }
            }
            d += WJ_SAMPLE_STEP;
        }
        Err(format!("ground[{}]", seen.trim()))
    }

    /// NR order: middle, right, left lane; low, middle, high level in each; first success.
    /// `why` collects the middle lane's failure per level (B93d diagnostics).
    fn cast(&self, pos: [f32; 3], f: [f32; 3], h: f32, r: f32, why: &mut String) -> Option<(usize, [f32; 3])> {
        let right = wj_right(f);
        let b = [pos[0], pos[1] + (h - r), pos[2]];
        for (lane, side) in [(0.0, false), (WJ_LANE_OFFSET, true), (-WJ_LANE_OFFSET, true)] {
            let bl = wj_add(b, right, lane);
            for level in 1..=3 {
                match self.level(bl, f, h, r, level, side) {
                    Ok(p) => return Some((level, p)),
                    Err(e) if !side => why.push_str(&format!(" L{level}:{e}")),
                    Err(_) => {}
                }
            }
        }
        None
    }

    /// B93d2: horizontal direction to the nearest wall at chest height (16-ray fan), with its angle from `f` in degrees
    /// (positive toward `wj_right(f)`).
    #[allow(dead_code)] // B93g: kept for diagnostics, no longer cast every frame
    fn wall_dir(&self, pos: [f32; 3], f: [f32; 3], h: f32, r: f32) -> Option<([f32; 3], f32)> {
        let right = wj_right(f);
        let o = [pos[0], pos[1] + h * 0.5, pos[2]];
        let mut best: Option<([f32; 3], f32, f32)> = None;
        for k in 0..16 {
            let a = k as f32 * std::f32::consts::TAU / 16.0;
            let (sn, cs) = a.sin_cos();
            let dir = [f[0] * cs + right[0] * sn, 0.0, f[2] * cs + right[2] * sn];
            if let Some((_, d)) = self.ray_near(o, dir, r + 0.6) {
                if best.is_none_or(|(_, b, _)| d < b) {
                    best = Some((dir, d, if a > std::f32::consts::PI { a - std::f32::consts::TAU } else { a }));
                }
            }
        }
        best.map(|(dir, _, a)| (dir, a.to_degrees()))
    }

    /// Wall side for ContactWallAngle: nearest of four horizontal rays at chest height.
    fn contact(&self, pos: [f32; 3], f: [f32; 3], h: f32, r: f32) -> Option<usize> {
        let right = wj_right(f);
        let o = [pos[0], pos[1] + h * 0.5, pos[2]];
        let dirs = [f, [-f[0], 0.0, -f[2]], [-right[0], 0.0, -right[2]], right];
        let mut best: Option<(usize, f32)> = None;
        for (i, dir) in dirs.iter().enumerate() {
            if let Some((_, d)) = self.ray_near(o, *dir, r + WJ_CONTACT_REACH) {
                if best.is_none_or(|(_, b)| d < b) {
                    best = Some((i, d));
                }
            }
        }
        best.map(|(i, _)| i)
    }
}

fn wj_set_marker(player: &mut PlayerIns, sp: i32, want: bool) {
    let has = chr_has_speffect(&player.chr_ins, sp);
    if want && !has {
        player.chr_ins.apply_speffect(sp, true);
    } else if !want && has {
        player.chr_ins.remove_speffect(sp);
    }
}

/// ER's own position set (0x45ff50), field writes if its bytes differ.
fn wj_place(player: &mut PlayerIns, at: [f32; 3]) {
    let physics = player.chr_ins.modules.as_mut().physics.as_mut() as *mut _ as usize;
    if !wj_set_position(physics, at) {
        let target = HavokPosition(at[0], at[1], at[2], 0.0);
        let physics = player.chr_ins.modules.as_mut().physics.as_mut();
        physics.position = target;
        physics.last_update_position = target;
        physics.chr_proxy_pos_update_requested = true;
    }
}

/// B93r (user 2026-12-08: the high climb still flashes back): the HKS starts Climb_*_Start in the behavior update, after
/// the pre-behavior task; easing it only from the next frame's pre-behavior drew one frame of the start pose (body 1.4 m
/// under the root) at the old position. The step runs again in ChrIns_PrePhysics of the same frame (idempotent per frame).
pub(crate) fn nr_walljump_prephysics(player: &mut PlayerIns) {
    let Ok(mut st) = WJ_STATE.try_lock() else { return };
    if st.climb.is_none() && !WJ_CLIMB_ANIMS.contains(&(crate::nightfarer_input::current_anim(player).0 % 1_000_000)) {
        return;
    }
    let anim = crate::nightfarer_input::current_anim(player).0 % 1_000_000;
    let p = player.chr_ins.modules.as_ref().physics.as_ref().position;
    let fresh = anim != st.prev_anim;
    let top = wj_climb_step(player, &mut st, anim, [p.0, p.1, p.2], Instant::now());
    if fresh && st.climb.is_some() && NF_MOVE_DEBUG {
        log_line(format!("[nightfarer] wall climb started in pre-physics (same frame as the HKS), top {top}"));
    }
}

fn wj_climb_step(player: &mut PlayerIns, st: &mut WjState, anim: i32, pos: [f32; 3], now: Instant) -> bool {
    // climb start (NR JumpTable 153 first frame): latch the last result of the same level and ease onto the ledge
    if anim != st.prev_anim {
        if let Some(i) = WJ_CLIMB_ANIMS.iter().position(|a| *a == anim) {
            let level = i + 1;
            // B93n: the climb anim always ends the NR jump velocity (no latch = the anim's own motion, never flying on)
            nrv_cancel();
            if let Some((landing, fd, at)) = st.last[level - 1].filter(|(_, _, at)| (now - *at).as_secs_f32() <= WJ_RESULT_KEEP_SECS) {
                let lv = level;
                let (oy, oz) = WJ_EASE_OFFSET[lv - 1];
                let offset = [fd[0] * oz, oy, fd[2] * oz];
                // NR: dist = |latched landing - character position| (B93f; B92 measured from the eased start point,
                // which made the high climb ease in 0.03 s)
                let dist = ((landing[0] - pos[0]).powi(2) + (landing[1] - pos[1]).powi(2) + (landing[2] - pos[2]).powi(2)).sqrt();
                let _ = at;
                // B93t: the easing starts from the body (NR: the captured model position) for every level
                let from = pos;
                st.climb = Some(WjClimb { level: lv, landing, offset, from, total: wj_ease_time(lv, dist), start: now, anim, done: false, lifted: false });
                if NF_MOVE_DEBUG {
                    log_line(format!(
                        "[nightfarer] wall climb level {lv}: body ({:.2},{:.2},{:.2}) root from ({:.2},{:.2},{:.2}) to ({:.2},{:.2},{:.2}), ease {:.3} s, offset y {:.3}",
                        pos[0], pos[1], pos[2], from[0], from[1], from[2], landing[0], landing[1], landing[2], wj_ease_time(lv, dist), offset[1]
                    ));
                }
            } else {
                st.climb = None;
                if NF_MOVE_DEBUG {
                    log_line(format!("[nightfarer] wall climb level {level}: no result of that level within {WJ_RESULT_KEEP_SECS} s, not eased"));
                }
            }
        }
    }
    st.prev_anim = anim;
    // B93f (user 2026-12-08: a jerk when the climb starts, NR has none): gravity is off while the position is eased
    // (it pulled the pinned character down between the writes) and the position is released once the easing ends
    // (B92 kept writing it for the whole Climb_*_Start).
    if let Some(mut c) = st.climb {
        if !WJ_CLIMB_FAMILY.contains(&anim) || (now - c.start).as_secs_f32() > 3.0 {
            if !c.lifted {
                player.chr_ins.modules.as_mut().physics.as_mut().gravity_disabled = false;
            }
            st.climb = None;
        } else if anim == c.anim {
            // B93t (user 2026-12-08: the high climb still steps back a little and the camera jumps up): NR's easing
            // update (0x3c36a0, read this round) moves the model from the captured model position (ease+0x20) to
            // physics + the level offset in the character frame (high: 1.435 m down, 0.5 m back = the hanging point
            // under the ledge) and keeps it there while Climb_*_Start plays; only when the easing object is cleared
            // (Climb_*_End) the model is back on the physics, which already sits on the ledge, and the End pose brings
            // the body up from 1.4 m below its root. B93s eased the root on to the landing inside the 0.07 s Start
            // (the body went up, then dropped back with the End pose). Now: ease from the body to landing + offset
            // over T (low: offset 0, the landing), hold it there through Start (gravity off), lift the root to the
            // landing on the first End frame (pre-physics, same frame). The camera is left to the game: offsets on top of
            // it (B93t fixed ease-out, B93u spring, B93v lock-on tag, which does not follow the player's pose) only
            // added jumps / lag (user 2026-12-08: the game's own follow is fine; removed in B93w).
            let t = (now - c.start).as_secs_f32();
            let p = if c.total <= 1e-4 { 1.0 } else { (t / c.total).min(1.0) };
            let to = [c.landing[0] + c.offset[0], c.landing[1] + c.offset[1], c.landing[2] + c.offset[2]];
            // B93r: the rise leads (done at 60 %), the step forward follows (from 30 %) so the capsule clears the corner
            let ky = (p / 0.6).min(1.0);
            let kh = ((p - 0.3) / 0.7).clamp(0.0, 1.0);
            let at = [
                c.from[0] + (to[0] - c.from[0]) * kh,
                c.from[1] + (to[1] - c.from[1]) * ky,
                c.from[2] + (to[2] - c.from[2]) * kh,
            ];
            if !c.done || c.level >= 2 {
                wj_place(player, at);
                player.chr_ins.modules.as_mut().physics.as_mut().gravity_disabled = !c.done || c.level >= 2;
            }
            if p >= 1.0 && !c.done {
                c.done = true;
                if c.level == 1 {
                    player.chr_ins.modules.as_mut().physics.as_mut().gravity_disabled = false;
                }
            }
            st.climb = Some(c);
        } else if !c.lifted {
            // first frame after Climb_*_Start (End / Idle): root on the landing
            let held = player.chr_ins.modules.as_ref().physics.as_ref().position;
            let lag = [held.0 - c.landing[0], held.1 - c.landing[1], held.2 - c.landing[2]];
            if c.level >= 2 {
                wj_place(player, c.landing);
            }
            player.chr_ins.modules.as_mut().physics.as_mut().gravity_disabled = false;
            c.lifted = true;
            st.climb = Some(c);
            if NF_MOVE_DEBUG {
                log_line(format!(
                    "[nightfarer] wall climb level {}: anim {anim} after the start, root lifted {:.2} m to the landing, camera lag ({:.2},{:.2},{:.2})",
                    c.level, -lag[1], lag[0], lag[1], lag[2]
                ));
            }
        }
        return st.climb.is_some_and(|c| c.done && anim == c.anim);
    }
    false
}

/// Per frame, local player.
fn nr_walljump_frame(player: &mut PlayerIns, now: Instant) {
    let Ok(mut st) = WJ_STATE.try_lock() else { return };
    let enabled = chr_has_speffect(&player.chr_ins, WJ_SP_GATE);
    let anim = crate::nightfarer_input::current_anim(player).0 % 1_000_000;
    let (pos, q, h, r, grounded, hit_wall) = {
        let physics = player.chr_ins.modules.as_ref().physics.as_ref();
        let p = physics.position;
        let hit_wall = unsafe { std::ptr::read_unaligned((physics as *const _ as *const u8).add(WJ_PHYS_HIT_WALL)) } != 0;
        ([p.0, p.1, p.2], physics.orientation, physics.hit_height, physics.hit_radius.max(0.2), physics.standing_on_solid_ground, hit_wall)
    };
    let f = wj_forward(q);
    let mut cast: Option<(usize, [f32; 3])> = None;
    let mut wall: Option<usize> = None;
    let climb_top;

    if pos.iter().all(|v| v.is_finite()) {
        if let Ok(havok) = unsafe { eldenring::cs::CSHavokMan::instance() } {
            // learn the map filters from the ground under the standing player (all filters until then)
            // B93d2 (user 2026-12-08: still no climb; every down probe missed): the B92 learning ray started inside the
            // player's capsule, so it may have learned the filters that see characters. Map filter = hits the ground
            // beside the standing player and does not see the player itself (NR queries the map only, filter 0x15).
            if st.mask == 0 && grounded {
                let right = wj_right(f);
                for (i, _) in WJ_FILTERS.iter().enumerate() {
                    let one = WjCaster { havok, player, mask: 1 << i, body: (pos, 0.0, 0.0) };
                    let beside = wj_add(wj_add(pos, right, r + 0.4), [0.0, 1.0, 0.0], 0.6);
                    if one.ray(beside, [0.0, -1.0, 0.0], 1.2).is_some_and(|(_, d)| d > 0.3 && d < 0.95) {
                        st.filter_hits[i] += 1;
                    }
                    let outside = wj_add(wj_add(pos, right, r + 0.6), [0.0, 1.0, 0.0], h * 0.5);
                    if one.ray(outside, [-right[0], 0.0, -right[2]], 0.8).is_some_and(|(_, d)| d > 0.45 && d < 0.75) {
                        st.self_hits[i] += 1;
                    }
                }
                st.learn_frames += 1;
                if st.learn_frames >= WJ_LEARN_FRAMES {
                    let n = st.learn_frames;
                    let mut ground = 0u16;
                    let mut map = 0u16;
                    for i in 0..WJ_FILTERS.len() {
                        if st.filter_hits[i] * 2 >= n {
                            ground |= 1 << i;
                            if st.self_hits[i] * 2 < n {
                                map |= 1 << i;
                            }
                        }
                    }
                    // NR queries filter 0x15 only: keep it alone when it qualifies as a map filter
                    st.mask = if map & 1 != 0 { 1 } else if map != 0 { map } else if ground != 0 { ground } else { 0x3ff };
                    if !st.logged_filters {
                        st.logged_filters = true;
                        log_line(format!(
                            "[nightfarer] wall jump: ray filters {:#05x} (ground {:?}, self {:?} of {n})",
                            st.mask, st.filter_hits, st.self_hits
                        ));
                    }
                }
            }
            let caster = WjCaster { havok, player, mask: if st.mask == 0 { 0x3ff } else { st.mask }, body: (pos, h, r) };
            // B93g (user 2026-12-08: the game stutters): cast only where the HKS reads env 710 — the jump-start climb
            // window (TAE SpEffect 102200, NF_WallClimbCheck, needs env 2012) and WallJumpStart (202420.., its
            // 5020/5021/5030/5031 windows). B92-B93f cast every airborne wall-contact frame (3 lanes x 3 levels, ~25 rays
            // each) plus a second fan-directed cast since B93e.
            let in_wall_start = (202420..202470).contains(&anim);
            let in_jump_window = hit_wall && chr_has_speffect(&player.chr_ins, 102200);
            if enabled && !grounded && (in_wall_start || in_jump_window) {
                let t0 = Instant::now();
                let mut why = String::new();
                // B93n (user 2026-12-08: a low ledge got the middle climb; B93m log: band value 0.22, middle from 0.2): the HKS
                // reads the result this frame and the climb starts after this frame's physics step, which a DLL jump row
                // still moves upward by v.y*dt (~0.1 m): test the ledge from there
                let lift = nrv_jump_rise_step();
                cast = caster.cast([pos[0], pos[1] + lift, pos[2]], f, h, r, &mut why);
                let cost = t0.elapsed().as_micros();
                st.cost_max_us = st.cost_max_us.max(cost);
                if NF_MOVE_DEBUG && st.why_at.is_none_or(|t| (now - t).as_secs_f32() >= 0.3) {
                    st.why_at = Some(now);
                    log_line(format!(
                        "[nightfarer] wall climb {} anim={anim} hit_wall={hit_wall} y={:.2} cost={cost}us:{why}",
                        if cast.is_some() { "hit" } else { "miss" },
                        pos[1]
                    ));
                }
            }
            if NF_MOVE_DEBUG
                && st.cost_max_us > 0
                && st.cost_at.is_none_or(|t| (now - t).as_secs_f32() >= 5.0)
            {
                st.cost_at = Some(now);
                log_line(format!("[nightfarer] wall climb cast cost max {} us (last 5 s)", st.cost_max_us));
                st.cost_max_us = 0;
            }
            if enabled && hit_wall {
                wall = caster.contact(pos, f, h, r);
            }
        }
    }
    if let Some((level, p)) = cast {
        if (1..=3).contains(&level) {
            st.last[level - 1] = Some((p, f, now));
        }
    }
    // B93 diagnostics: one line whenever gate / airborne-wall-contact / cast result changes
    if NF_MOVE_DEBUG {
        let bits = (enabled as u8) | ((grounded as u8) << 1) | ((hit_wall as u8) << 2) | ((cast.map_or(0, |(lv, _)| lv as u8)) << 3);
        if bits != st.diag_bits {
            st.diag_bits = bits;
            log_line(format!(
                "[nightfarer] wall jump state: gate165015={enabled} grounded={grounded} hit_wall={hit_wall} cast={:?} anim={anim} mask={:#05x} capsule h={h:.2} r={r:.2}",
                cast.map(|(lv, _)| lv), st.mask
            ));
        }
    }

    climb_top = wj_climb_step(player, &mut st, anim, pos, now);
    drop(st);

    for (i, sp) in WJ_SP_CAST.iter().enumerate() {
        wj_set_marker(player, *sp, cast.is_some_and(|(lv, _)| lv == i + 1));
    }
    wj_set_marker(player, WJ_SP_CLIMB_TOP, climb_top);
    for (i, sp) in WJ_SP_WALL.iter().enumerate() {
        wj_set_marker(player, *sp, wall == Some(i));
    }
}

#[cfg(test)]
mod nr_walljump_tests {
    use super::*;

    #[test]
    fn ease_time_follows_nr() {
        assert!((wj_ease_time(1, 1.35) - 0.5 * WJ_JT153_LEN).abs() < 1e-5);
        assert!((wj_ease_time(2, 40.0) - 0.9 * WJ_JT153_LEN).abs() < 1e-5);
        assert_eq!(wj_ease_time(3, 0.0), 0.0);
    }

    #[test]
    fn wall_buckets_match_nr_selector() {
        assert_eq!(wj_wall_bucket(0.0), 0);
        assert_eq!(wj_wall_bucket(170.0), 1);
        assert_eq!(wj_wall_bucket(-90.0), 2);
        assert_eq!(wj_wall_bucket(90.0), 3);
    }

    #[test]
    fn forward_and_right_are_left_handed() {
        let f = wj_forward(eldenring::rotation::Quaternion(0.0, 0.0, 0.0, 1.0));
        assert_eq!(f, [0.0, 0.0, -1.0]);
        assert_eq!(wj_right(f), [-1.0, -0.0, 0.0]);
        // 90 degrees about +Y turns +Z toward +X
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let g = wj_forward(eldenring::rotation::Quaternion(0.0, s, 0.0, s));
        assert!((g[0] + 1.0).abs() < 1e-5 && g[2].abs() < 1e-5);
    }
}
