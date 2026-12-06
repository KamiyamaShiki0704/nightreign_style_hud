// Transplantation feat-nr-nightfarers-to-er B50/B53: Duchess "Restage" phantom (NR JamaisVu replay clone).
// Static RE: Saved/mod-probe/feat-nr-nightfarers-to-er/20261119-duchess-phantom-re/README.md (NR model) and
//            Saved/mod-probe/feat-nr-nightfarers-to-er/20261119-duchess-phantom-fix/README.md (this revision).
//
// NR (nightreign.exe): stateInfo 601 -> CSChrJamaisVuModule::Request (0x44a340) -> CSJamaisVuMan (0x143C137A0).
// For every restaged enemy the engine spawns CSJamaisVuReplayEnemyIns (an EnemyIns clone of the same c%04d model,
// source chr_type copied, 0x3e54e0), driven by CSJamaisVuReplayManipulator (0x3a8ce0): pose + behaviour state of the
// first record, fade-in 0.55 s + FX 460801, then replay the enemy's last 3.0 s at speed 1.0, fade-out 0.55 s + FX.
// The replay writes animation_ctrl+0x1C = recorded anim id (0x3993c0) and feeds the recorded behaviour-sync
// snapshot to CSChrBehaviorSyncModule (0x4090b0 first record, 0x408db0 each later record): the same packet ER/NR
// use to mirror a remote character's Havok behaviour graph (events, synced variables, active states).
//
// ER 2.7.2 counterpart (no new engine class):
// - clone: debug-creator EnemyIns (same chr/npc param, NpcThinkParam 9998 = no logic), source chr_type kept;
// - animation: per frame CSChrBehaviorSyncModule capture 0x423b20 on the source (ER sender 0x3cec10 does the
//   same for network packets) and apply 0x422de0 on the clone (ER receiver 0x3d37e0), plus anim_ctrl+0x1C;
//   EMEVD request_animation_id is only a fallback (it fires "W_Event%04d", 0x43ab70 -> 0xc15a10, which enemy
//   graphs only define for event animations, so attack/move ids were silently dropped -> static clone);
// - look: SpEffect 889130370 -> SpEffectVfx phantomParamOverwriteType 2 / Id 370 (vfx module 0x488b80 writes
//   vfx+0x44, read by GetPhantomParamId 0x3f0c20). The old ChrType::BloodstainGhost made the vfx module skip
//   that work (0x488910: CharacterTypeProperties.disable_behavior) -> GetPhantomParamId fell back to the
//   bloodstain (red) role phantom and no SpEffect VFX/flash ran. Fallback: ChrIns+0x540 (read first);
// - harmless: team type 5 (row and column of ER's team relation matrix 0x143B1F0D8 are all CSTeamTypeNeutral,
//   so its attacks validate against nobody but self and nobody targets it), SpEffect 889130370 zeroes attack
//   power, DISABLED_HIT + invincible, capsule/player collision off, lock-on off;
// - fade: native FadeIn 0x3edce0 / FadeOut 0x3edd20 (base_transparency).
//
// Threading: the HUD render loop only queues (duchess_phantom_begin) and enables/clears; recording, spawning and
// playback run on the game thread in ChrIns_PreClothSafe (after HavokBehavior and the physics step, before cloth
// and ChrIns_PostPhysics, so the pose written here is what the model update uses this frame).
//
// Integration (state.rs): duchess_phantom_frame (per frame), duchess_phantom_begin (handle_duchess_skill),
// duchess_phantom_clear (role change); runtime.rs: duchess_phantom_task() inside ironeye_pre_camera_task.
// Data (closure): PhantomParam 370/371, SpEffect/VFX 889130370 (shader + appear flash + zero attack) and
// 889130371 (fade-out flash).
//
// B57 (user test 2026-11-20: no phantom at all; Saved/.../20261120-duchess-phantom2/README.md):
// - capture: the old gate read CSChrBehaviorModule +0x1770/+0x1771 as "behaviour ready". They are per-frame change
//   flags (0x41bdf0: +0x1770 = event ring processed this frame 0xc1b5d0, +0x1771 = +0x1772 || 0xc1b3d0; cleared by
//   0x41a2e0/0x41a340) that let the network sender skip unchanged frames, so only 3-4 of ~178 frames were recorded
//   and the clone was bound with "behaviour sync off" (static). The receiver's only check is sync+0x10 (0x423780).
// - look: the clone now carries the PhantomParam id in ChrIns+0x540 every frame, the slot GetPhantomParamId reads
//   first, as NR's JamaisVu clone class hard-wires PCP+0xE0 = 370 (vslot +0x4F8); the SpEffect keeps the flash and
//   the zero attack. PhantomParam 370 itself was rescaled to alpha 0.13 / edge A 0.18 (below every visible ER row;
//   only the hidden row 891 is lower) and is raised in closure-plan-duchess.json.
// - diagnostics: bind / shown / first sync / release lines (alive time, sync and anim-match counts, base
//   transparency, render flag, phantom ids) for the next in-game test.

use std::collections::VecDeque;

/// NR PlayerCommonParam row 0 values read by the JamaisVu code (RE README 1.8).
const DUCHESS_PHANTOM_WINDOW_SECONDS: f32 = 3.0; // +0xCC record window
const DUCHESS_PHANTOM_FADE_SECONDS: f32 = 0.55; // +0xE4 fade-in / +0xE8 fade-out
const DUCHESS_PHANTOM_SPEED: f32 = 1.0; // +0xDC playback speed
const DUCHESS_PHANTOM_MAX: usize = 5; // +0xC1 budget (NR: single 1, rider+mount 2)
/// Samples older than the window are dropped; the cap is a safety net (~8 s at 60 fps).
const DUCHESS_PHANTOM_SAMPLE_CAP: usize = 512;
/// Recording candidates: nearest enemies within this distance (restage radius DUCHESS_REPLAY_RADIUS = 8 m).
const DUCHESS_PHANTOM_TRACK_RADIUS: f32 = 20.0;
const DUCHESS_PHANTOM_TRACK_MAX: usize = 16;
/// GA NpcThinkParam 9998: logicId -1, battleGoalID -1 (only such row in GA).
const DUCHESS_PHANTOM_THINK_NONE: i32 = 9998;
/// Debug creator request not consumed / not bound within this time -> give up.
const DUCHESS_PHANTOM_BIND_TIMEOUT: Duration = Duration::from_millis(1500);

/// true: SpEffect 889130370 on the clone (appear flash initSfx 208930801, zero attack, VFX override 370) and
/// 889130371 at the fade-out. The shader itself no longer depends on it: ChrIns+0x540 = DUCHESS_PHANTOM_PARAM_ID
/// every frame (B57; compare 371 by changing DUCHESS_PHANTOM_PARAM_ID or the 370 row).
const DUCHESS_PHANTOM_VIA_SPEFFECT: bool = true;
/// ER team relation matrix (78 x 78 CSTeamType* at 0x143B1F0D8, row stride 79 qwords): teams 0, 3 and 5 are
/// CSTeamTypeNeutral against every team in both directions. Neutral::validate only accepts self-target attacks.
/// B53-B60 team of every clone (no longer written: B61 A/B below); kept for the record and the tests.
#[allow(dead_code)]
const DUCHESS_PHANTOM_TEAM_TYPE: u8 = 5;
/// build.md B61 (seventh test round, B60 trace: every clone's physics position, last-update position and ChrCtrl model
/// matrix read (0, 0, 0) from the second frame after the bind, before any behaviour sync was applied, with or without the
/// network anim id, and all clones jumped to the same (32, 0, -8) by frame 60): the clone's transform is driven by
/// something else than our placement, for every variant since B53. The one write all those variants share and B50 (the
/// clone that stood where it was placed) and the Revenant's debug-spawned souls (team 47, same flag set) do not: team 5,
/// one of ER's network-phantom teams. Presses alternate: odd = team 0 (also neutral to every team in the relation matrix),
/// even = the source's own team (harmless through SpEffect 889130370 zero attack power, DISABLED_HIT, no AI).
const DUCHESS_PHANTOM_TEAM_NEUTRAL_LOCAL: u8 = 0;
/// build.md B62 (eighth test round, B61 trace: team 0 and the source's team (48 / 6) both read (0, 0, 0) from the
/// second frame on, so the team is not it either; every clone is team 0 now). What only the clones do and the Revenant's
/// debug-spawned souls (same creator, positions fine) never do: we move them, from the bind frame on, with a havok proxy
/// sync request, while the creator may still be finishing the character. Each clone (not each press) takes the next of
/// four variants: V0 no physics writes, V1 written every frame without proxy sync requests, V2 no writes with the
/// Revenant souls' flag set, V3 written every frame with both proxy sync requests (B53-B61).
/// build.md B63 (ninth test round, B62 trace): only V3 lost its position (frame 2 at (0, 0, 0), released after 0.19 s);
/// V0 / V1 / V2 played to the end. Without a proxy request the engine keeps its own havok proxy position, so V1's
/// position writes were dropped as well: every surviving clone moved by its own root motion from the spawn point (= the
/// first sample). V1 also writes the recorded orientation every frame and was the one the user saw replay right beside
/// its enemy; V0 / V2 keep the creator's default facing. The hookshot pull (nightfarer_slots.rs) moves ordinary enemies
/// with the CSChrPhysicsModule 0x91 proxy request alone, without the ChrCtrl position sync bit V3 also set. Clones now
/// alternate between:
///   V1 orientation + position written every frame, no proxy request (what the user saw right in B62)
///   V4 V1, plus the 0x91 proxy request from the replay start on (never the ChrCtrl bit, never while fading in), so
///      the clone follows the recorded path instead of its own root motion
/// build.md B64 (tenth test round, B63 trace, user: "all look fine"): V4 sat within 0.1 m of the recorded path one
/// frame after its first request (replay mean 0.20 m, fade-out 0.02 m); V1 drifted up to 6.5 m and was released twice in
/// its fade-out. Every clone is V4 now, and the request also runs during the fade-in once the clone has its map info
/// (ChrIns +0x48; null on the bind frame): without it the replayed root motion carried V4 clones up to 4.7 m away while
/// they faded in, and they jumped back at the replay start.
const DUCHESS_PHANTOM_V4: u32 = 1;
const SP_DUCHESS_PHANTOM: i32 = 889130370;
const SP_DUCHESS_PHANTOM_END_FLASH: i32 = 889130371;
const DUCHESS_PHANTOM_PARAM_ID: i32 = 370;
/// ER 2.7.x ("1.17" layout, see runtime_layout.rs): ChrIns+0x540; earlier layout: +0x538.
const CHR_PHANTOM_OVERRIDE_PRE_117_OFFSET: usize = 0x538;
const CHR_PHANTOM_OVERRIDE_117_OFFSET: usize = 0x540;

/// ER 2.7.2 ChrIns fade helpers (same code as NR 0x3cd7c0 / 0x3cd800):
/// FadeIn(chr, seconds, start_alpha): if 0 <= start_alpha <= 1 then base_transparency = start_alpha;
/// base_transparency_modifier = (1 - base_transparency) / seconds. FadeOut: modifier = (0 - alpha) / seconds.
const ER_272_CHR_FADE_IN_RVA: usize = 0x3edce0;
const ER_272_CHR_FADE_OUT_RVA: usize = 0x3edd20;
const ER_272_CHR_FADE_BYTES: [u8; 21] = [
    0xf3, 0x0f, 0x5c, 0x99, 0x4c, 0x02, 0x00, 0x00, // subss xmm3,[rcx+0x24C]
    0xf3, 0x0f, 0x5e, 0xd9, // divss xmm3,xmm1
    0xf3, 0x0f, 0x11, 0x99, 0x50, 0x02, 0x00, 0x00, // movss [rcx+0x250],xmm3
    0xc3,
];
const ER_272_CHR_FADE_TAIL: [usize; 2] = [0x1d, 0x1d]; // 0x3edcfd - 0x3edce0, 0x3edd3d - 0x3edd20
type ChrFadeFn = unsafe extern "system" fn(*mut ChrIns, f32, f32);

/// ER 2.7.2 CSChrBehaviorSyncModule (ChrIns modules +0x30, vft 0x2a38c88):
/// capture 0x423b20(module, out) = NR 0x40a130, used by the network sender 0x3cec10 for local characters;
/// apply 0x422de0(module, in) = NR 0x408db0/0x4090b0, used by the network receiver 0x3d37e0 for remote ones.
/// State layout: +0x00 u32[16] synced variables (count +0x14C), +0x40 u64[32] active states (count +0x14E),
/// +0x140 u16[4] fired event indices (count +0x14D), +0x148 u32 layer mask. Both check module+0x10 (hkb).
const ER_272_BEH_SYNC_CAPTURE_RVA: usize = 0x423b20;
const ER_272_BEH_SYNC_APPLY_RVA: usize = 0x422de0;
const ER_272_BEH_SYNC_CAPTURE_SIG: [(usize, &[u8]); 2] = [
    // mov rax,rsp; push rbp; push rdi; push r12; push r14; push r15; mov rbp,rsp; sub rsp,0x50; mov [rbp-0x30],-2
    (0, &[
        0x48, 0x8b, 0xc4, 0x55, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8b, 0xec, 0x48, 0x83, 0xec, 0x50,
        0x48, 0xc7, 0x45, 0xd0, 0xfe, 0xff, 0xff, 0xff,
    ]),
    // 0x423c22 mov [rsi+0x14C],bl (variable count)
    (0x102, &[0x88, 0x9e, 0x4c, 0x01, 0x00, 0x00]),
];
const ER_272_BEH_SYNC_APPLY_SIG: [(usize, &[u8]); 2] = [
    // push rbp,rsi,rdi,r12,r13,r14,r15; mov rbp,rsp; sub rsp,0x60; mov [rbp-0x38],-2
    (0, &[
        0x40, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8b, 0xec, 0x48, 0x83, 0xec,
        0x60, 0x48, 0xc7, 0x45, 0xc8, 0xfe, 0xff, 0xff, 0xff,
    ]),
    // 0x422e7c cmp [r13+0x14C],r12b (variable count)
    (0x9c, &[0x45, 0x38, 0xa5, 0x4c, 0x01, 0x00, 0x00]),
];
/// ChrInsModuleContainer: +0x28 CSChrBehaviorModule, +0x30 CSChrBehaviorSyncModule, +0xB8 CSChrVfxModule.
const ER_272_MODULES_BEHAVIOR_OFFSET: usize = 0x28;
const ER_272_MODULES_BEHAVIOR_SYNC_OFFSET: usize = 0x30;
const ER_272_MODULES_VFX_OFFSET: usize = 0xB8;
/// CSChrVfxModule +0x44: SpEffectVfx phantom override of this frame (-2 = none; 0x488910 / 0x488b80).
const ER_272_VFX_PHANTOM_ID_OFFSET: usize = 0x44;
/// The only precondition of capture (0x423b20) and of the receiver (0x423780 before apply 0x422de0).
/// Not 0x41baf0 (+0x1770 || +0x1771): those are this frame's change flags, see the B57 header note.
const ER_272_BEH_SYNC_HKB_OFFSET: usize = 0x10;
/// ChrCtrl+0x170: current anim id the sender puts in the packet (+0x16C); receiver writes it to
/// ChrCtrl+0x20 (animation ctrl) +0x1C (0x3c4cf0; read only through the "remote" lookup 0x3c4ae0).
const ER_272_CHR_CTRL_ANIM_ID_OFFSET: usize = 0x170;
const ER_272_CHR_CTRL_ANIM_CTRL_OFFSET: usize = 0x20;
const ER_272_ANIM_CTRL_NET_ANIM_OFFSET: usize = 0x1c;

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct DuchessBehaviorSyncState([u8; 0x150]);

impl DuchessBehaviorSyncState {
    const ZERO: Self = Self([0; 0x150]);
}

type BehaviorSyncFn = unsafe extern "system" fn(*mut u8, *mut DuchessBehaviorSyncState);

#[derive(Clone, Copy)]
struct DuchessBehaviorSyncNative {
    capture: BehaviorSyncFn,
    apply: BehaviorSyncFn,
}

static DUCHESS_BEHAVIOR_SYNC: LazyLock<Option<DuchessBehaviorSyncNative>> = LazyLock::new(|| {
    if !uses_er_117_chr_layout() {
        log_line("[nightfarer] duchess phantom: behaviour sync off (not the ER 1.17 layout)");
        return None;
    }
    let image = Program::current().image().as_ptr() as usize;
    let matches = |rva: usize, sig: &[(usize, &[u8])]| {
        sig.iter().all(|(offset, bytes)| {
            let live = unsafe { std::slice::from_raw_parts((image + rva + offset) as *const u8, bytes.len()) };
            live == *bytes
        })
    };
    if !matches(ER_272_BEH_SYNC_CAPTURE_RVA, &ER_272_BEH_SYNC_CAPTURE_SIG)
        || !matches(ER_272_BEH_SYNC_APPLY_RVA, &ER_272_BEH_SYNC_APPLY_SIG)
    {
        log_line("[nightfarer] duchess phantom: behaviour sync off (2.7.2 signature mismatch)");
        return None;
    }
    Some(DuchessBehaviorSyncNative {
        capture: unsafe { std::mem::transmute::<usize, BehaviorSyncFn>(image + ER_272_BEH_SYNC_CAPTURE_RVA) },
        apply: unsafe { std::mem::transmute::<usize, BehaviorSyncFn>(image + ER_272_BEH_SYNC_APPLY_RVA) },
    })
});

#[derive(Clone, Copy)]
struct DuchessPhantomSample {
    at: Instant,
    position: HavokPosition,
    orientation: eldenring::rotation::Quaternion,
    /// time_act current anim (fallback request when behaviour sync is unavailable).
    anim_id: i32,
    /// ChrCtrl+0x170 (what the network sender records next to the sync state).
    net_anim_id: i32,
    sync_valid: bool,
    sync: DuchessBehaviorSyncState,
}

struct DuchessPhantomTrack {
    npc_id: i32,
    npc_param_id: i32,
    chr_type: ChrType,
    samples: VecDeque<DuchessPhantomSample>,
    seen: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DuchessPhantomStage {
    /// Waiting for the shared debug creator.
    Queued,
    /// Request written; waiting for `last_created_chr` to change.
    Requested,
    /// NR states 1-2: first record applied, fading in, holding the first pose.
    FadingIn,
    /// NR state 3: replaying the clip.
    Playing,
    /// NR states 4-5: fade-out started; released after the fade.
    FadingOut,
}

struct DuchessPhantom {
    source: FieldInsHandle,
    npc_id: i32,
    npc_param_id: i32,
    chr_type: ChrType,
    /// Snapshot of the source's last DUCHESS_PHANTOM_WINDOW_SECONDS, oldest first, times relative to [0].
    clip: Vec<(f32, DuchessPhantomSample)>,
    stage: DuchessPhantomStage,
    requested_at: Instant,
    /// First motion sample on the same activation-relative timeline as the damage queue.
    play_at: Instant,
    /// Time the clone entered its current stage.
    stage_at: Instant,
    creator_previous: usize,
    handle: Option<FieldInsHandle>,
    character: usize,
    /// Next clip sample whose behaviour state has not been applied yet.
    next_sample: usize,
    last_anim: i32,
    /// build.md B64: always DUCHESS_PHANTOM_V4 (kept for the log lines).
    variant: u32,
    /// B64 trace: the frame of the first proxy request (0 = none yet) and the orientation placed last.
    proxy_frame: u32,
    last_orientation: Option<eldenring::rotation::Quaternion>,
    /// B60: the behaviour sync also writes the recorded network animation id into anim_ctrl+0x1C (kept on: the B60 trace
    /// showed the transform reset with and without it).
    net_anim: bool,
    /// B60 trace: frames stepped since the bind.
    frames: u32,
    /// B61: where this clone was placed last frame, and the frames in a row the engine moved it far away from there
    /// (the B60 clones sat in the block origin / a fixed point, inside the map geometry, and cost frame time).
    last_target: Option<HavokPosition>,
    drift_frames: u32,
    /// The source's render-group masks (ChrIns +0x25C, 3 x 0x20), copied every frame while the source resolves.
    render_mask: Option<[u8; CHR_RENDER_MASK_LEN]>,
    /// The source's visibility fields at bind / shown / mid-replay (diagnostics).
    source_vis: Option<ChrVisibility>,
    /// B57 diagnostics (log only).
    diag: DuchessPhantomDiag,
}

/// build.md B58: what decides whether a character is drawn, read raw so the log shows the engine's own values.
/// ER 2.7.2 0x3fbf00 (per frame): ChrIns +0x1C4 bit 4 = in the view frustum (0x3fc149); bit 3 = render-group mask
/// +0x25C intersects the current display groups (0x3fc181 -> 0x1dbc70 / 0x1dbf70), cleared when +0x48 is null
/// (0x3fc16b). B50's clone (BloodstainGhost type, few flags) was seen; every B53+ clone (source type) was not.
const CHR_FLAGS_OFFSET: usize = 0x1C4;
const CHR_MAP_INFO_OFFSET: usize = 0x48;
const CHR_RENDER_MASK_OFFSET: usize = 0x25C;
const CHR_RENDER_MASK_LEN: usize = 0x60;

#[derive(Clone, Copy)]
struct ChrVisibility {
    flags: [u8; 8],
    map_info: bool,
    mask: [u8; CHR_RENDER_MASK_LEN],
    base: f32,
    keyframe: f32,
    tint: f32,
    camouflage: f32,
    deactivate: f32,
    fade_start: f32,
    /// B59: physics position and the model's own world AABB (min, max) from its location exporter.
    pos: [f32; 3],
    aabb: Option<([f32; 3], [f32; 3])>,
}

/// B59: ChrIns -> CSChrModelIns -> CSFD4ModelItem (+owning_model must point back) -> location exporter -> AABB.
fn chr_model_aabb(chr: &ChrIns) -> Option<([f32; 3], [f32; 3])> {
    use eldenring::cs::{CSFD4LocationGxModelMatricesAndAabbExporter, CSFD4ModelItem, CSModelIns};
    let read = |address: usize| -> usize { unsafe { std::ptr::read_unaligned(address as *const usize) } };
    let model_ins = unsafe { std::ptr::read_unaligned(std::ptr::addr_of!(chr.chr_model_ins) as *const usize) };
    if model_ins == 0 {
        return None;
    }
    let item = read(model_ins + std::mem::offset_of!(CSModelIns, model_item));
    if item == 0 || read(item + std::mem::offset_of!(CSFD4ModelItem, owning_model)) != model_ins {
        return None;
    }
    let exporter = read(item + std::mem::offset_of!(CSFD4ModelItem, location_aabb_exporter));
    if exporter == 0 {
        return None;
    }
    let aabb = exporter + std::mem::offset_of!(CSFD4LocationGxModelMatricesAndAabbExporter, aabb);
    let v = unsafe { std::ptr::read_unaligned(aabb as *const [f32; 8]) };
    Some(([v[0], v[1], v[2]], [v[4], v[5], v[6]]))
}

fn chr_visibility(chr: &ChrIns) -> ChrVisibility {
    let base_ptr = std::ptr::from_ref(chr).cast::<u8>();
    let mut flags = [0u8; 8];
    let mut mask = [0u8; CHR_RENDER_MASK_LEN];
    let map_info = unsafe {
        std::ptr::copy_nonoverlapping(base_ptr.add(CHR_FLAGS_OFFSET), flags.as_mut_ptr(), flags.len());
        std::ptr::copy_nonoverlapping(base_ptr.add(CHR_RENDER_MASK_OFFSET), mask.as_mut_ptr(), mask.len());
        base_ptr.add(CHR_MAP_INFO_OFFSET).cast::<usize>().read_unaligned() != 0
    };
    ChrVisibility {
        flags,
        map_info,
        mask,
        base: chr.base_transparency,
        keyframe: chr.opacity_keyframes_multiplier,
        tint: chr.tint_alpha_multiplier,
        camouflage: chr.camouflage_transparency,
        deactivate: chr.squared_deactivation_distance.max(0.0).sqrt(),
        fade_start: chr.squared_fade_out_start_distance.max(0.0).sqrt(),
        pos: {
            let p = chr.modules.as_ref().physics.as_ref().position;
            [p.0, p.1, p.2]
        },
        aabb: chr_model_aabb(chr),
    }
}

impl ChrVisibility {
    fn summary(&self) -> String {
        format!(
            "flags {:02x} {:02x} {:02x} {:02x} {:02x} (render group {}, on screen {}, render {}), map info {}, mask {} bytes set, \
             alpha base {:.2} keyframe {:.2} tint {:.2} camo {:.2}, deactivate {:.0} m / fade {:.0} m, pos ({:.1} {:.1} {:.1}),              model aabb {}",
            self.flags[0],
            self.flags[1],
            self.flags[2],
            self.flags[3],
            self.flags[4],
            self.flags[0] & 0x08 != 0,
            self.flags[0] & 0x10 != 0,
            self.flags[1] & 0x08 != 0,
            if self.map_info { "present" } else { "null" },
            self.mask.iter().filter(|b| **b != 0).count(),
            self.base,
            self.keyframe,
            self.tint,
            self.camouflage,
            self.deactivate,
            self.fade_start,
            self.pos[0],
            self.pos[1],
            self.pos[2],
            match self.aabb {
                Some((min, max)) => format!(
                    "center ({:.1} {:.1} {:.1}) size ({:.1} {:.1} {:.1})",
                    (min[0] + max[0]) * 0.5,
                    (min[1] + max[1]) * 0.5,
                    (min[2] + max[2]) * 0.5,
                    max[0] - min[0],
                    max[1] - min[1],
                    max[2] - min[2]
                ),
                None => "n/a".to_string(),
            },
        )
    }
}

#[derive(Default)]
struct DuchessPhantomDiag {
    bound_at: Option<Instant>,
    /// Clip samples whose behaviour-sync state was applied to the clone.
    sync_applied: u32,
    /// Seconds after binding when the first state was applied (the clone's behaviour became ready).
    first_sync_after: Option<f32>,
    /// Playing frames, and frames whose clone anim (time_act) equals a recorded anim of the last ~0.1 s.
    anim_frames: u32,
    anim_matches: u32,
    shown_logged: bool,
    mid_logged: bool,
}

struct DuchessPhantoms {
    tracks: HashMap<FieldInsHandle, DuchessPhantomTrack>,
    ghosts: Vec<DuchessPhantom>,
    generation: u64,
}

static DUCHESS_PHANTOMS: LazyLock<Mutex<DuchessPhantoms>> = LazyLock::new(|| {
    Mutex::new(DuchessPhantoms { tracks: HashMap::new(), ghosts: Vec::new(), generation: 0 })
});
/// Set by the HUD loop while the local player is the Duchess; read by the game-thread task.
static DUCHESS_PHANTOM_ACTIVE: AtomicBool = AtomicBool::new(false);
/// build.md B58 (fourth test round, 2026-11-20: the B57 plain opaque copy was not seen either, so the clone is not drawn at
/// all): Restage presses alternate between B50's flag set (odd presses; the B50 clone was seen) and the full B53+ set with
/// the render-group bit forced (even presses). Both draw the phantom look and copy the source's render-group masks.
/// B62: superseded by the per-clone variants (DUCHESS_PHANTOM_VARIANTS); kept for the record and the tests.
#[allow(dead_code)]
const DUCHESS_PHANTOM_ALTERNATE_FLAGS: bool = true;
// build.md B59 (fifth test round: no phantom on any of 6 presses; every visibility field of the clone matched the
// source's): the flag-set A/B is closed. B60 (sixth round: phantoms seen, but in the wrong place; B59 log: the clone's
// physics position read (0, 0, 0) at every step start after the bind and its model AABB sat at the block origin, for
// both character types): the type A/B is closed too (source type kept). Every clone now applies the behaviour state
// before it is placed and writes last_update_position with the position; the presses alternate the one write the
// network receiver path adds: odd = with the anim_ctrl+0x1C network anim id (B53-B59), even = without it. A per-frame
// trace (first 8 frames, then every 30) logs the engine's position, last-update position, ChrCtrl model matrix
// translation and havok proxy pointer.
static DUCHESS_PHANTOM_PRESSES: AtomicU32 = AtomicU32::new(0);

fn duchess_phantom_current_anim(chr: &ChrIns) -> i32 {
    let ta = chr.modules.time_act.as_ref();
    let n = ta.anim_queue.len();
    if n == 0 {
        return -1;
    }
    ta.anim_queue[ta.read_idx as usize % n].anim_id
}

fn duchess_phantom_is_ghost(state: &DuchessPhantoms, chr: &ChrIns) -> bool {
    let address = chr as *const ChrIns as usize;
    state.ghosts.iter().any(|g| g.character == address || g.handle == Some(chr.field_ins_handle))
}

/// HUD loop, per frame. `duchess`: the local player is the Duchess (otherwise everything is released).
fn duchess_phantom_frame(world_chr_man: &mut WorldChrMan, duchess: bool, _now: Instant) {
    if duchess {
        DUCHESS_PHANTOM_ACTIVE.store(true, Ordering::Relaxed);
        return;
    }
    if DUCHESS_PHANTOM_ACTIVE.load(Ordering::Relaxed)
        || DUCHESS_PHANTOMS.lock().is_ok_and(|s| !s.ghosts.is_empty() || !s.tracks.is_empty())
    {
        duchess_phantom_clear(world_chr_man);
    }
}

/// Game thread (ChrIns_PreClothSafe, see runtime.rs): record, spawn, replay, release.
fn duchess_phantom_task() {
    if !DUCHESS_PHANTOM_ACTIVE.load(Ordering::Relaxed) || loading_state::screen_active() != Some(false) {
        return;
    }
    let Ok(world_chr_man) = (unsafe { WorldChrMan::instance_mut() }) else { return };
    if world_chr_man.main_player.is_none() {
        return;
    }
    let Ok(mut state) = DUCHESS_PHANTOMS.lock() else { return };
    let generation = revenant_cleanup::generation();
    if state.generation != generation {
        // Session/world changed: handles and pointers may name unrelated units; the engine owns the old clones.
        if !state.ghosts.is_empty() {
            log_line(format!(
                "[nightfarer] duchess phantom: session changed, {} phantom(s) left to the engine",
                state.ghosts.len()
            ));
        }
        state.generation = generation;
        state.ghosts.clear();
        state.tracks.clear();
    }
    let now = Instant::now();
    duchess_phantom_record(&mut state, world_chr_man, now);
    duchess_phantom_drive(&mut state, world_chr_man, now);
}

/// Same candidates as the replay damage (scholar_reject_reason), except that a temporary TAE lock-on block
/// (ChrActionFlag 49, e.g. leap/burrow windows) must not punch holes into the recorded motion.
fn duchess_phantom_recordable(chr: &ChrIns) -> bool {
    match scholar_reject_reason(chr) {
        None => true,
        Some(ScholarRejectReason::Hidden) => {
            !scholar_is_lockable(chr) && !scholar_is_event_hidden(chr) && !scholar_is_excluded_model(chr)
        }
        Some(_) => false,
    }
}

/// Records pose, anim and behaviour-sync state of the nearest candidate enemies.
fn duchess_phantom_record(state: &mut DuchessPhantoms, world_chr_man: &WorldChrMan, now: Instant) {
    for track in state.tracks.values_mut() {
        track.seen = false;
    }
    let window = Duration::from_secs_f32(DUCHESS_PHANTOM_WINDOW_SECONDS + 0.25);
    let Some(player) = world_chr_man.main_player.as_ref() else { return };
    let player_pos = player.chr_ins.modules.as_ref().physics.as_ref().position;
    let mut recorded = 0;
    for entry in world_chr_man.chr_inses_by_distance().iter() {
        if recorded >= DUCHESS_PHANTOM_TRACK_MAX {
            break;
        }
        let chr = unsafe { entry.chr_ins.as_ref() };
        if !duchess_phantom_recordable(chr)
            || duchess_phantom_is_ghost(state, chr)
            || distance_havok(player_pos, scholar_chr_physics_position(chr)) > DUCHESS_PHANTOM_TRACK_RADIUS
        {
            continue;
        }
        recorded += 1;
        let physics = chr.modules.as_ref().physics.as_ref();
        let mut sample = DuchessPhantomSample {
            at: now,
            position: physics.position,
            orientation: physics.orientation,
            anim_id: duchess_phantom_current_anim(chr),
            net_anim_id: duchess_phantom_net_anim(chr),
            sync_valid: false,
            sync: DuchessBehaviorSyncState::ZERO,
        };
        sample.sync_valid = duchess_phantom_capture(chr, &mut sample.sync);
        let track = state.tracks.entry(chr.field_ins_handle).or_insert_with(|| DuchessPhantomTrack {
            npc_id: chr.npc_id,
            npc_param_id: chr.npc_param_id,
            chr_type: chr.chr_type,
            samples: VecDeque::new(),
            seen: true,
        });
        track.seen = true;
        track.samples.push_back(sample);
        while track.samples.len() > DUCHESS_PHANTOM_SAMPLE_CAP
            || track.samples.front().is_some_and(|s| now.duration_since(s.at) > window)
        {
            track.samples.pop_front();
        }
    }
    state.tracks.retain(|_, track| track.seen);
}

/// Called by handle_duchess_skill with the replay targets (distance order). Queues one phantom per target.
fn duchess_phantom_begin(targets: &[FieldInsHandle], now: Instant) {
    let Ok(mut state) = DUCHESS_PHANTOMS.lock() else { return };
    let window = Duration::from_secs_f32(DUCHESS_PHANTOM_WINDOW_SECONDS);
    let press = DUCHESS_PHANTOM_PRESSES.fetch_add(1, Ordering::Relaxed);
    let net_anim = true;
    let mut queued = 0;
    for source in targets {
        if state.ghosts.len() >= DUCHESS_PHANTOM_MAX {
            break;
        }
        if state.ghosts.iter().any(|g| g.source == *source) {
            continue; // NR: one replay per chr at a time
        }
        let Some(track) = state.tracks.get(source) else { continue };
        let samples: Vec<DuchessPhantomSample> =
            track.samples.iter().copied().filter(|s| now.duration_since(s.at) <= window).collect();
        if samples.len() < 2 || track.npc_id <= 0 || track.npc_param_id <= 0 {
            continue;
        }
        let t0 = samples[0].at;
        let synced = samples.iter().filter(|s| s.sync_valid).count();
        let clip: Vec<(f32, DuchessPhantomSample)> =
            samples.iter().map(|s| (s.at.duration_since(t0).as_secs_f32(), *s)).collect();
        // B57: expect "N samples, ~N with behaviour sync" (B53 recorded only 3-4 of ~178).
        log_line(format!(
            "[nightfarer] duchess phantom: queue npc {} ({} samples, {} with behaviour sync, {:.2} s, press {} -> {})",
            track.npc_id,
            clip.len(),
            synced,
            clip.last().map_or(0.0, |c| c.0),
            press + 1,
            "V4"
        ));
        let (npc_id, npc_param_id, chr_type) = (track.npc_id, track.npc_param_id, track.chr_type);
        state.ghosts.push(DuchessPhantom {
            source: *source,
            npc_id,
            npc_param_id,
            chr_type,
            clip,
            stage: DuchessPhantomStage::Queued,
            requested_at: now,
            play_at: now + (t0 - duchess_replay_window_start(now)),
            stage_at: now,
            creator_previous: 0,
            handle: None,
            character: 0,
            next_sample: 0,
            last_anim: -1,
            variant: DUCHESS_PHANTOM_V4,
            proxy_frame: 0,
            last_orientation: None,
            net_anim,
            frames: 0,
            last_target: None,
            drift_frames: 0,
            render_mask: None,
            source_vis: None,
            diag: DuchessPhantomDiag::default(),
        });
        queued += 1;
    }
    log_line(format!("[nightfarer] duchess phantom: {queued} queued, {} active", state.ghosts.len()));
}

fn duchess_phantom_drive(state: &mut DuchessPhantoms, world_chr_man: &mut WorldChrMan, now: Instant) {
    // 1. Bind the pending request / submit the next one (the debug creator handles one request at a time).
    let creator_busy = world_chr_man.debug_chr_creator().spawn;
    if let Some(ghost) = state.ghosts.iter_mut().find(|g| g.stage == DuchessPhantomStage::Requested) {
        if !creator_busy {
            if let Some(mut created) = world_chr_man.debug_chr_creator().last_created_chr {
                let chr = unsafe { created.as_mut() };
                if chr as *mut ChrIns as usize != ghost.creator_previous
                    && chr.npc_id == ghost.npc_id
                    && chr.npc_param_id == ghost.npc_param_id
                {
                    ghost.handle = Some(chr.field_ins_handle);
                    ghost.character = chr as *mut ChrIns as usize;
                    ghost.stage_at = now;
                    ghost.stage = DuchessPhantomStage::FadingIn;
                    ghost.diag.bound_at = Some(now);
                    let player_pos = world_chr_man
                        .main_player
                        .as_ref()
                        .map(|p| p.chr_ins.modules.as_ref().physics.as_ref().position);
                    if let Some(source) = world_chr_man.chr_ins_by_handle(&ghost.source) {
                        let vis = chr_visibility(source);
                        ghost.render_mask = Some(vis.mask);
                        ghost.source_vis = Some(vis);
                    }
                    prepare_duchess_phantom(chr, ghost, now, player_pos);
                }
            }
        }
    } else if !creator_busy && !revenant_cleanup::pending() {
        if let Some(ghost) = state.ghosts.iter_mut().find(|g| g.stage == DuchessPhantomStage::Queued) {
            let first = ghost.clip[0].1;
            ghost.creator_previous =
                world_chr_man.debug_chr_creator().last_created_chr.map_or(0, |c| c.as_ptr() as usize);
            world_chr_man.spawn_debug_character(&ChrDebugSpawnRequest {
                chr_id: ghost.npc_id,
                chara_init_param_id: 0,
                npc_param_id: ghost.npc_param_id,
                npc_think_param_id: DUCHESS_PHANTOM_THINK_NONE,
                event_entity_id: 0,
                talk_id: 0,
                is_player: false,
                pos_x: first.position.0,
                pos_y: first.position.1,
                pos_z: first.position.2,
            });
            ghost.requested_at = now;
            ghost.stage = DuchessPhantomStage::Requested;
        }
    }

    // 2. Hold / play / fade / release.
    let fade = Duration::from_secs_f32(DUCHESS_PHANTOM_FADE_SECONDS);
    let mut index = 0;
    while index < state.ghosts.len() {
        let ghost = &mut state.ghosts[index];
        // B58: the source (still alive and drawn nearby) lends its render-group masks; its fields go to the log.
        if ghost.handle.is_some() {
            if let Some(source) = world_chr_man.chr_ins_by_handle(&ghost.source) {
                let vis = chr_visibility(source);
                ghost.render_mask = Some(vis.mask);
                ghost.source_vis = Some(vis);
            }
        }
        let release: Option<&'static str> = match ghost.stage {
            DuchessPhantomStage::Queued => None,
            DuchessPhantomStage::Requested => (now.duration_since(ghost.requested_at)
                > DUCHESS_PHANTOM_BIND_TIMEOUT)
                .then_some("bind timeout"),
            DuchessPhantomStage::FadingIn | DuchessPhantomStage::Playing | DuchessPhantomStage::FadingOut => {
                match duchess_phantom_chr(world_chr_man, ghost) {
                    None => Some("clone lost (handle no longer resolves)"),
                    Some(chr) => {
                        if duchess_phantom_drifted(chr, ghost) {
                            Some("transform overridden by the engine (10 frames > 6 m from where the replay should be)")
                        } else {
                            duchess_phantom_step(chr, ghost, now, fade).then_some("finished")
                        }
                    }
                }
            }
        };
        if let Some(reason) = release {
            let ghost = state.ghosts.swap_remove(index);
            release_duchess_phantom(world_chr_man, &ghost, reason, now);
        } else {
            index += 1;
        }
    }
}

/// One frame of a bound clone. Returns true when it can be released.
fn duchess_phantom_step(chr: &mut ChrIns, ghost: &mut DuchessPhantom, now: Instant, fade: Duration) -> bool {
    // B58: the engine's own visibility fields of this frame, before this frame's writes (log only).
    let engine_vis = chr_visibility(chr);
    ghost.frames += 1;
    // B64: also the first 4 frames after the first proxy request.
    let after_start = ghost.proxy_frame > 0 && ghost.frames - ghost.proxy_frame <= 4;
    if ghost.frames <= 8 || ghost.frames % 30 == 0 || after_start {
        if crate::revenant_cleanup::log_enabled() {
            duchess_phantom_trace(chr, ghost);
        }
    }
    // Shader id, render flag, harmless state: every frame (ChrIns+0x540 replaces the B53 "SpEffect ran out" rewrite).
    duchess_phantom_maintain(chr, ghost.render_mask.as_ref());
    if ghost.stage == DuchessPhantomStage::FadingIn && now >= ghost.play_at {
        duchess_phantom_log_shown(chr, ghost, now, &engine_vis);
        ghost.stage = DuchessPhantomStage::Playing;
        ghost.stage_at = now;
    }
    match ghost.stage {
        DuchessPhantomStage::FadingIn => {
            // Hold the first pose until its recorded time on the skill's replay clock.
            if ghost.next_sample == 0 {
                duchess_phantom_apply_until(chr, ghost, 0.0, now); // behaviour was not ready at bind time
            }
            let first = ghost.clip[0].1;
            // B64: hold the first record with the proxy request too, as soon as the creator has finished the clone.
            let proxy = ghost.variant == DUCHESS_PHANTOM_V4 && engine_vis.map_info;
            duchess_phantom_place(chr, ghost, &first, proxy);
            false
        }
        DuchessPhantomStage::Playing => {
            let tau = now.duration_since(ghost.play_at).as_secs_f32() * DUCHESS_PHANTOM_SPEED;
            if !ghost.diag.mid_logged && tau >= 1.5 {
                ghost.diag.mid_logged = true;
                let apart = ghost.source_vis.map_or(-1.0, |v| {
                    let d = [engine_vis.pos[0] - v.pos[0], engine_vis.pos[1] - v.pos[1], engine_vis.pos[2] - v.pos[2]];
                    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
                });
                log_line(format!(
                    "[nightfarer] duchess phantom: npc {} mid-replay ({}, {:.2} m from the source now, chr_type {:?}): clone [{}] | source [{}]",
                    ghost.npc_id,
                    duchess_phantom_variant(ghost.variant),
                    apart,
                    chr.chr_type,
                    engine_vis.summary(),
                    ghost.source_vis.map_or("source gone".to_string(), |v| v.summary()),
                ));
            }
            let recorded = duchess_phantom_pose(chr, ghost, tau, now);
            ghost.diag.anim_frames += 1;
            let current = duchess_phantom_current_anim(chr);
            if current >= 0 && ghost.clip[recorded].iter().any(|(_, s)| s.anim_id == current) {
                ghost.diag.anim_matches += 1;
            }
            let length = ghost.clip.last().map_or(0.0, |c| c.0);
            if tau >= length {
                // NR state 4: fade-out + FX PlayerCommonParam+0xF0 (460801) on the clone.
                duchess_phantom_fade(chr, false);
                if DUCHESS_PHANTOM_VIA_SPEFFECT {
                    chr.apply_speffect(SP_DUCHESS_PHANTOM_END_FLASH, true);
                }
                ghost.stage = DuchessPhantomStage::FadingOut;
                ghost.stage_at = now;
            }
            false
        }
        DuchessPhantomStage::FadingOut => {
            if let Some(&(_, last)) = ghost.clip.last() {
                let proxy = ghost.variant == DUCHESS_PHANTOM_V4;
                duchess_phantom_place(chr, ghost, &last, proxy);
            }
            now.duration_since(ghost.stage_at) >= fade
        }
        DuchessPhantomStage::Queued | DuchessPhantomStage::Requested => false,
    }
}

/// B60 trace (log only): what the engine left in the clone since our last write. CSChrPhysicsModule +0x98 = havok
/// character proxy (fsrs: chr_proxy right after the 0x91-0x93 flags and 4 padding bytes).
const PHYSICS_CHR_PROXY_OFFSET: usize = 0x98;

fn duchess_phantom_trace(chr: &ChrIns, ghost: &DuchessPhantom) {
    let physics = chr.modules.as_ref().physics.as_ref();
    let p = physics.position;
    let l = physics.last_update_position;
    let proxy = unsafe {
        std::ptr::read_unaligned(
            (std::ptr::from_ref(physics).cast::<u8>()).add(PHYSICS_CHR_PROXY_OFFSET).cast::<usize>(),
        )
    };
    let m = unsafe { std::ptr::read_unaligned(std::ptr::addr_of!(chr.chr_ctrl.as_ref().model_matrix).cast::<[f32; 16]>()) };
    // B63: where we placed it last frame and how far the engine left it from there (position and facing).
    let target = ghost.last_target.unwrap_or(ghost.clip[0].1.position);
    let facing = ghost.last_orientation.map_or(-1.0, |q| duchess_phantom_angle_deg(physics.orientation, q));
    log_line(format!(
        "[nightfarer] duchess phantom trace npc {} frame {} ({:?}, {}): pos ({:.2} {:.2} {:.2}) placed ({:.2} {:.2} {:.2}) \
         off {:.2} m, facing off {:.0} deg | last ({:.2} {:.2} {:.2}) model mtx ({:.2} {:.2} {:.2}) proxy {}",
        ghost.npc_id,
        ghost.frames,
        ghost.stage,
        duchess_phantom_variant(ghost.variant),
        p.0,
        p.1,
        p.2,
        target.0,
        target.1,
        target.2,
        distance_havok(p, target),
        facing,
        l.0,
        l.1,
        l.2,
        m[12],
        m[13],
        m[14],
        if proxy != 0 { "set" } else { "null" },
    ));
}

/// Rotation angle between two unit quaternions in degrees (sign-insensitive). Pure, unit tested.
fn duchess_phantom_angle_deg(a: eldenring::rotation::Quaternion, b: eldenring::rotation::Quaternion) -> f32 {
    let dot = (a.0 * b.0 + a.1 * b.1 + a.2 * b.2 + a.3 * b.3).abs().min(1.0);
    2.0 * dot.acos().to_degrees()
}

/// B61: true once the engine kept the clone more than DUCHESS_PHANTOM_DRIFT_METERS away from our placement for
/// DUCHESS_PHANTOM_DRIFT_FRAMES frames in a row (then it is released instead of sitting in the map geometry).
const DUCHESS_PHANTOM_DRIFT_METERS: f32 = 6.0;
const DUCHESS_PHANTOM_DRIFT_FRAMES: u32 = 10;

fn duchess_phantom_drifted(chr: &ChrIns, ghost: &mut DuchessPhantom) -> bool {
    let Some(target) = ghost.last_target else { return false };
    let p = chr.modules.as_ref().physics.as_ref().position;
    if distance_havok(p, target) > DUCHESS_PHANTOM_DRIFT_METERS {
        ghost.drift_frames += 1;
    } else {
        ghost.drift_frames = 0;
    }
    ghost.drift_frames >= DUCHESS_PHANTOM_DRIFT_FRAMES
}

fn duchess_phantom_chr<'a>(world_chr_man: &'a mut WorldChrMan, ghost: &DuchessPhantom) -> Option<&'a mut ChrIns> {
    let handle = ghost.handle?;
    let chr = world_chr_man.debug_chr_set.chr_ins_by_handle_mut(&handle)?;
    (chr as *mut ChrIns as usize == ghost.character).then_some(chr)
}

/// NR state 0: pose and behaviour state of the first record, shader + appear flash, fade-in 0.55 s.
fn prepare_duchess_phantom(
    chr: &mut ChrIns,
    ghost: &mut DuchessPhantom,
    now: Instant,
    player_pos: Option<HavokPosition>,
) {
    // NR copies the source chr_type (0x3e54e0). Never a ghost type here: CharacterTypeProperties.disable_behavior
    // makes the vfx module skip SpEffect VFX (no phantom override, no flash) and disables HKS acts.
    let created_type = chr.chr_type;
    let created_vis = chr_visibility(chr);
    let created_team = chr.team_type;
    chr.chr_type = ghost.chr_type;
    duchess_phantom_maintain(chr, ghost.render_mask.as_ref());
    if DUCHESS_PHANTOM_VIA_SPEFFECT {
        chr.apply_speffect(SP_DUCHESS_PHANTOM, true);
    }
    let first = ghost.clip[0].1;
    duchess_phantom_place(chr, ghost, &first, false);
    ghost.next_sample = 0;
    duchess_phantom_apply_until(chr, ghost, 0.0, now);
    chr.base_transparency = 0.0;
    duchess_phantom_fade(chr, true);
    log_line(format!(
        "[nightfarer] duchess phantom: npc {} as created (team {} -> {}): clone [{}] | source [{}]",
        ghost.npc_id,
        created_team,
        chr.team_type,
        created_vis.summary(),
        ghost.source_vis.map_or("source gone".to_string(), |v| v.summary()),
    ));
    let synced = ghost.clip.iter().filter(|c| c.1.sync_valid).count();
    log_line(format!(
        "[nightfarer] duchess phantom: bound npc {} ({} samples, {} with sync, behaviour sync {}, clone sync module {}, \
         chr_type {:?} -> {:?}, phantom param {} [{}], {:.1} m from player, {})",
        ghost.npc_id,
        ghost.clip.len(),
        synced,
        if DUCHESS_BEHAVIOR_SYNC.is_some() && synced > 0 { "on" } else { "off" },
        if duchess_behavior_sync_module(chr).is_some() { "ready" } else { "not ready yet" },
        created_type,
        chr.chr_type,
        DUCHESS_PHANTOM_PARAM_ID,
        duchess_phantom_param_summary(DUCHESS_PHANTOM_PARAM_ID),
        player_pos.map_or(-1.0, |p| distance_havok(p, first.position)),
        duchess_phantom_variant(ghost.variant),
    ));
}

fn duchess_phantom_variant(variant: u32) -> &'static str {
    if variant == DUCHESS_PHANTOM_V4 {
        "V4 proxy request once the clone has map info"
    } else {
        "placed without proxy request"
    }
}

/// End of the fade-in (NR state 2 -> 3): what decides whether the clone can be seen.
fn duchess_phantom_log_shown(chr: &ChrIns, ghost: &mut DuchessPhantom, now: Instant, engine_vis: &ChrVisibility) {
    if ghost.diag.shown_logged {
        return;
    }
    ghost.diag.shown_logged = true;
    let physics = chr.modules.as_ref().physics.as_ref();
    log_line(format!(
        "[nightfarer] duchess phantom: npc {} engine view at the end of the fade-in: clone [{}] | source [{}]",
        ghost.npc_id,
        engine_vis.summary(),
        ghost.source_vis.map_or("source gone".to_string(), |v| v.summary()),
    ));
    log_line(format!(
        "[nightfarer] duchess phantom: npc {} shown after {:.2} s ({}): base_transparency {:.2} (rate {:.2}), render {}, \
         phantom +0x540 {} / vfx {}, model param module {}, chr model ins {}, place error {:.2} m, sync applied {}",
        ghost.npc_id,
        ghost.diag.bound_at.map_or(0.0, |t| now.duration_since(t).as_secs_f32()),
        duchess_phantom_variant(ghost.variant),
        chr.base_transparency,
        chr.base_transparency_modifier,
        chr.chr_flags1c5.enable_render(),
        duchess_phantom_read_override(chr),
        duchess_phantom_vfx_phantom_id(chr).map_or("n/a".to_string(), |id| id.to_string()),
        if duchess_phantom_model_param_module(chr) { "present" } else { "missing" },
        if unsafe { std::ptr::read(std::ptr::addr_of!(chr.chr_model_ins) as *const usize) } != 0 { "present" } else { "missing" },
        distance_havok(physics.position, ghost.clip[0].1.position),
        ghost.diag.sync_applied,
    ));
}

/// Every frame while bound: phantom shader, rendered, no AI/incoming damage, neutral team, no collision with
/// characters, not lockable. B58: the source's render-group masks are copied and the render-group bit is forced (the
/// B58 logs showed both already fine; kept, harmless).
fn duchess_phantom_maintain(chr: &mut ChrIns, render_mask: Option<&[u8; CHR_RENDER_MASK_LEN]>) {
    // NR's clone class returns PCP+0xE0 = 370 from its own GetPhantomParamId; ChrIns+0x540 is the ER slot read first.
    duchess_phantom_write_override(chr, DUCHESS_PHANTOM_PARAM_ID);
    chr.team_type = DUCHESS_PHANTOM_TEAM_NEUTRAL_LOCAL;
    // B62's V2 (the Revenant souls' smaller flag set) placed no better than the full set below; retired in B63.
    if let Some(mask) = render_mask {
        unsafe {
            std::ptr::copy_nonoverlapping(
                mask.as_ptr(),
                std::ptr::from_mut(chr).cast::<u8>().add(CHR_RENDER_MASK_OFFSET),
                CHR_RENDER_MASK_LEN,
            );
        }
    }
    update_runtime_chr_debug_flags(
        chr,
        CHR_DEBUG_FORCE_LOADED | CHR_DEBUG_DISABLED_HIT,
        CHR_DEBUG_FORCE_UNLOADED | CHR_DEBUG_CHARACTER_DISABLED | CHR_DEBUG_DISABLED_UPDATES,
    );
    chr.chr_flags1c4.set_no_gravity(true);
    chr.chr_flags1c5.set_is_invincible(true);
    chr.modules.action_flag.action_modifiers_flags.set_disable_floating_gauge_display(true);
    // NR state 1 sets the clone's show bit before the fade-in.
    chr.chr_flags1c5.set_enable_render(true);
    chr.chr_flags1c4.set_is_render_group_enabled(true);
    chr.chr_flags1c4.set_force_update(true);
    chr.chr_flags1c8.set_is_active(true);
    chr.chr_activation_flags.set_activation_enabled(true);
    {
        let ctrl = chr.chr_ctrl.as_mut();
        // Persistent ChrCtrl flags; the chr ctrl update recomputes the collision filter when they change
        // (0x3c8c90 / 0x3c8620 -> 0x3caeb0, 0x3cb210). Re-asserted in case TAE windows clear them.
        ctrl.flags.set_disable_player_collision(true);
        ctrl.flags.set_disable_character_capsule_collision(true);
        // TAE-driven (ChrActionFlag 49); also makes scholar_reject_reason skip the clone.
        ctrl.modifier.as_mut().data.action_flags.set_disable_lock_on(true);
    }
}

fn duchess_phantom_override_offset() -> usize {
    versioned_chr_offset(CHR_PHANTOM_OVERRIDE_PRE_117_OFFSET, CHR_PHANTOM_OVERRIDE_117_OFFSET, uses_er_117_chr_layout())
}

fn duchess_phantom_write_override(chr: &mut ChrIns, phantom_param_id: i32) {
    let offset = duchess_phantom_override_offset();
    unsafe {
        std::ptr::write_unaligned(std::ptr::from_mut(chr).cast::<u8>().add(offset).cast::<i32>(), phantom_param_id);
    }
}

fn duchess_phantom_read_override(chr: &ChrIns) -> i32 {
    let offset = duchess_phantom_override_offset();
    unsafe { std::ptr::read_unaligned(std::ptr::from_ref(chr).cast::<u8>().add(offset).cast::<i32>()) }
}

/// Diagnostics: CSChrVfxModule +0x44 (SpEffectVfx phantom override of this frame, -2 = none).
fn duchess_phantom_vfx_phantom_id(chr: &ChrIns) -> Option<i32> {
    if !uses_er_117_chr_layout() {
        return None;
    }
    let modules = std::ptr::from_ref(chr.modules.as_ref()).cast::<u8>();
    unsafe {
        let vfx = modules.add(ER_272_MODULES_VFX_OFFSET).cast::<*const u8>().read();
        (!vfx.is_null()).then(|| vfx.add(ER_272_VFX_PHANTOM_ID_OFFSET).cast::<i32>().read_unaligned())
    }
}

/// Diagnostics: CSChrModelParamModifierModule (modules+0xD0); the model update 0x3f8210 applies the PhantomParam
/// through it (0x43b880 / 0x43c010) and skips the shader when it is null.
fn duchess_phantom_model_param_module(chr: &ChrIns) -> bool {
    let modules = std::ptr::from_ref(chr.modules.as_ref()).cast::<u8>();
    unsafe { !modules.add(0xD0).cast::<*const u8>().read().is_null() }
}

/// Diagnostics: the PhantomParam row the clone is drawn with.
fn duchess_phantom_param_summary(id: i32) -> String {
    let Ok(repository) = (unsafe { SoloParamRepository::instance() }) else {
        return "no param repository".to_string();
    };
    match repository.get::<eldenring::cs::PhantomParam>(id as u32) {
        Some(row) => format!(
            "alpha {:.2}, edge A {:.2}, front A {:.2}, glow {:.2}",
            row.alpha(),
            row.edge_color_a(),
            row.front_color_a(),
            row.glow_scale()
        ),
        None => "row missing".to_string(),
    }
}

/// Native fade when the ER 2.7.2 bytes match, otherwise the same arithmetic on the fsrs fields.
fn duchess_phantom_fade(chr: &mut ChrIns, fade_in: bool) {
    let image = Program::current().image().as_ptr() as usize;
    let (rva, tail) = if fade_in {
        (ER_272_CHR_FADE_IN_RVA, ER_272_CHR_FADE_TAIL[0])
    } else {
        (ER_272_CHR_FADE_OUT_RVA, ER_272_CHR_FADE_TAIL[1])
    };
    let live = unsafe { std::slice::from_raw_parts((image + rva + tail) as *const u8, ER_272_CHR_FADE_BYTES.len()) };
    if uses_er_117_chr_layout() && live == ER_272_CHR_FADE_BYTES {
        let fade: ChrFadeFn = unsafe { std::mem::transmute(image + rva) };
        // start_alpha -1: keep the current base_transparency (prepare set it to 0 for the fade-in).
        unsafe { fade(chr, DUCHESS_PHANTOM_FADE_SECONDS, -1.0) };
    } else {
        let target = if fade_in { 1.0 } else { 0.0 };
        chr.base_transparency_modifier = (target - chr.base_transparency) / DUCHESS_PHANTOM_FADE_SECONDS;
    }
}

/// CSChrBehaviorSyncModule of a character whose behaviour graph is bound: sync+0x10 set (the receiver's 0x423780
/// test and capture's own early-out). The behaviour module must exist too: capture reads its +0xB00 container.
/// B57: no longer gated on CSChrBehaviorModule +0x1770/+0x1771 (this frame's change flags, not readiness).
fn duchess_behavior_sync_module(chr: &ChrIns) -> Option<*mut u8> {
    DUCHESS_BEHAVIOR_SYNC.as_ref()?;
    let modules = std::ptr::from_ref(chr.modules.as_ref()).cast::<u8>();
    unsafe {
        let behavior = modules.add(ER_272_MODULES_BEHAVIOR_OFFSET).cast::<*const u8>().read();
        let sync = modules.add(ER_272_MODULES_BEHAVIOR_SYNC_OFFSET).cast::<*mut u8>().read();
        if behavior.is_null() || sync.is_null() {
            return None;
        }
        if sync.add(ER_272_BEH_SYNC_HKB_OFFSET).cast::<usize>().read() == 0 {
            return None;
        }
        Some(sync)
    }
}

/// Read-only on the source: copies synced variables, this frame's fired events and active states.
fn duchess_phantom_capture(chr: &ChrIns, out: &mut DuchessBehaviorSyncState) -> bool {
    let Some(native) = *DUCHESS_BEHAVIOR_SYNC else { return false };
    let Some(module) = duchess_behavior_sync_module(chr) else { return false };
    *out = DuchessBehaviorSyncState::ZERO;
    unsafe { (native.capture)(module, out) };
    true
}

fn duchess_phantom_net_anim(chr: &ChrIns) -> i32 {
    if DUCHESS_BEHAVIOR_SYNC.is_none() {
        return -1;
    }
    let ctrl = std::ptr::from_ref(chr.chr_ctrl.as_ref()).cast::<u8>();
    unsafe { ctrl.add(ER_272_CHR_CTRL_ANIM_ID_OFFSET).cast::<i32>().read() }
}

/// ER receiver 0x3d39a4 / NR 0x3a98e0: animation ctrl +0x1C = recorded anim id, then apply the sync state.
fn duchess_phantom_apply_sync(chr: &mut ChrIns, sample: &DuchessPhantomSample, write_net_anim: bool) -> bool {
    let Some(native) = *DUCHESS_BEHAVIOR_SYNC else { return false };
    if !sample.sync_valid {
        return false;
    }
    let Some(module) = duchess_behavior_sync_module(chr) else { return false };
    let ctrl = std::ptr::from_mut(chr.chr_ctrl.as_mut()).cast::<u8>();
    unsafe {
        let anim_ctrl = ctrl.add(ER_272_CHR_CTRL_ANIM_CTRL_OFFSET).cast::<*mut u8>().read();
        if write_net_anim && !anim_ctrl.is_null() {
            anim_ctrl.add(ER_272_ANIM_CTRL_NET_ANIM_OFFSET).cast::<i32>().write(sample.net_anim_id);
        }
        let mut state = sample.sync;
        (native.apply)(module, &mut state);
    }
    true
}

/// Clip samples [next, end) are due at replay time `tau` (sample time <= tau). Pure, unit tested.
fn duchess_phantom_due_range(times: &[f32], next: usize, tau: f32) -> std::ops::Range<usize> {
    let end = times.iter().position(|t| *t > tau).unwrap_or(times.len());
    next.min(end)..end
}

/// More than this many due samples (a clone whose behaviour only just became ready): apply the newest only,
/// instead of firing a burst of stale events.
const DUCHESS_PHANTOM_MAX_CATCH_UP: usize = 8;

/// Applies every recorded behaviour state up to `tau` in order (events of skipped frames are kept).
fn duchess_phantom_apply_until(chr: &mut ChrIns, ghost: &mut DuchessPhantom, tau: f32, now: Instant) {
    let times: Vec<f32> = ghost.clip.iter().map(|c| c.0).collect();
    let mut due = duchess_phantom_due_range(&times, ghost.next_sample, tau);
    if due.is_empty() {
        return;
    }
    if DUCHESS_BEHAVIOR_SYNC.is_some()
        && ghost.clip[due.end - 1].1.sync_valid
        && duchess_behavior_sync_module(chr).is_none()
    {
        return; // the clone's behaviour is still loading: keep the samples for the next frame
    }
    if due.len() > DUCHESS_PHANTOM_MAX_CATCH_UP {
        due = due.end - 1..due.end;
    }
    let mut synced = false;
    for i in due.clone() {
        if duchess_phantom_apply_sync(chr, &ghost.clip[i].1, ghost.net_anim) {
            synced = true;
            ghost.diag.sync_applied += 1;
        }
    }
    ghost.next_sample = due.end;
    if synced && ghost.diag.first_sync_after.is_none() {
        let after = ghost.diag.bound_at.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        ghost.diag.first_sync_after = Some(after);
        log_line(format!(
            "[nightfarer] duchess phantom: npc {} behaviour sync applied from clip t {:.2} s ({:.2} s after bind)",
            ghost.npc_id,
            ghost.clip[due.end - 1].0,
            after
        ));
    }
    if !synced {
        // Fallback without behaviour sync: EMEVD ForceAnimation path (only "W_Event%04d" animations exist).
        let anim = ghost.clip[due.end - 1].1.anim_id;
        if anim >= 0 && anim != ghost.last_anim {
            chr.modules.as_mut().event.as_mut().request_animation_id = anim;
            ghost.last_anim = anim;
        }
    }
}

/// Recorded samples whose anim counts as "the clone follows" at a frame: the current one and ~0.1 s before it
/// (the applied state reaches the clone's time_act in its next behaviour update).
const DUCHESS_PHANTOM_ANIM_MATCH_SAMPLES: usize = 6;

/// Clip indices for the anim-match diagnostic around sample `prev`. Pure, unit tested.
fn duchess_phantom_match_window(prev: usize) -> std::ops::Range<usize> {
    prev.saturating_sub(DUCHESS_PHANTOM_ANIM_MATCH_SAMPLES)..prev + 1
}

/// NR state 3: pose and behaviour at replay time `tau` (seconds since the window start). Returns the recorded
/// samples used for the anim-match diagnostic.
fn duchess_phantom_pose(
    chr: &mut ChrIns,
    ghost: &mut DuchessPhantom,
    tau: f32,
    now: Instant,
) -> std::ops::Range<usize> {
    let clip = &ghost.clip;
    let next = clip.iter().position(|c| c.0 > tau).unwrap_or(clip.len() - 1);
    let prev = next.saturating_sub(1);
    let recorded = duchess_phantom_match_window(prev);
    let (t0, a) = clip[prev];
    let (t1, b) = clip[next];
    let k = if t1 > t0 { ((tau - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { 1.0 };
    let lerp = |x: f32, y: f32| x + (y - x) * k;
    let position = HavokPosition(
        lerp(a.position.0, b.position.0),
        lerp(a.position.1, b.position.1),
        lerp(a.position.2, b.position.2),
        a.position.3,
    );
    let orientation = duchess_phantom_nlerp(a.orientation, b.orientation, k);
    let mut placed = a;
    placed.position = position;
    placed.orientation = orientation;
    // B60: behaviour state first, the position last (nothing after it in this step can move the clone again)
    duchess_phantom_apply_until(chr, ghost, tau, now);
    let proxy = ghost.variant == DUCHESS_PHANTOM_V4;
    duchess_phantom_place(chr, ghost, &placed, proxy);
    recorded
}

/// B63: position, last-update position and orientation every frame (V1). `proxy` (V4 from the replay start on) adds
/// the CSChrPhysicsModule 0x91 request that moves the havok proxy there (the hookshot pull's way); the ChrCtrl
/// position sync bit is never set (B53-B62 V3: the clone sat at (0, 0, 0) from the next frame on).
fn duchess_phantom_place(chr: &mut ChrIns, ghost: &mut DuchessPhantom, sample: &DuchessPhantomSample, proxy: bool) {
    ghost.last_target = Some(sample.position);
    ghost.last_orientation = Some(sample.orientation);
    if proxy && ghost.proxy_frame == 0 {
        ghost.proxy_frame = ghost.frames.max(1);
        log_line(format!(
            "[nightfarer] duchess phantom: npc {} first proxy request at frame {} ({:?})",
            ghost.npc_id, ghost.proxy_frame, ghost.stage
        ));
    }
    let physics = chr.modules.as_mut().physics.as_mut();
    physics.position = sample.position;
    physics.last_update_position = sample.position;
    physics.orientation = sample.orientation;
    physics.interpolated_orientation = sample.orientation;
    if proxy {
        physics.chr_proxy_pos_update_requested = true;
    }
}

fn duchess_phantom_nlerp(
    a: eldenring::rotation::Quaternion,
    b: eldenring::rotation::Quaternion,
    k: f32,
) -> eldenring::rotation::Quaternion {
    let dot = a.0 * b.0 + a.1 * b.1 + a.2 * b.2 + a.3 * b.3;
    let s = if dot < 0.0 { -1.0 } else { 1.0 };
    let q = [
        a.0 + (s * b.0 - a.0) * k,
        a.1 + (s * b.1 - a.1) * k,
        a.2 + (s * b.2 - a.2) * k,
        a.3 + (s * b.3 - a.3) * k,
    ];
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt().max(1e-6);
    eldenring::rotation::Quaternion(q[0] / len, q[1] / len, q[2] / len, q[3] / len)
}

/// Same retirement as the Revenant debug souls: hide now, native destruction deferred to FrameEnd.
fn release_duchess_phantom(world_chr_man: &mut WorldChrMan, ghost: &DuchessPhantom, reason: &str, now: Instant) {
    let Some(handle) = ghost.handle else {
        // A request that never bound: the creator result (if it appears later) is left to the world unload.
        log_line(format!("[nightfarer] duchess phantom for {} not bound ({reason})", ghost.source));
        return;
    };
    // B57: alive ~4.1 s (0.55 fade-in + 3.0 replay + 0.55 fade-out) when finished; sync applied ~= clip samples;
    // a high anim match means the clone really replays the recorded animations.
    log_line(format!(
        "[nightfarer] duchess phantom: release npc {} ({reason}, stage {:?}, alive {:.2} s, sync applied {}/{} samples, \
         anim match {}/{} frames)",
        ghost.npc_id,
        ghost.stage,
        ghost.diag.bound_at.map_or(0.0, |t| now.duration_since(t).as_secs_f32()),
        ghost.diag.sync_applied,
        ghost.clip.len(),
        ghost.diag.anim_matches,
        ghost.diag.anim_frames,
    ));
    let Some(chr) = duchess_phantom_chr(world_chr_man, ghost) else { return };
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
    let character = chr as *mut ChrIns as usize;
    revenant_cleanup::stage(world_chr_man, handle, character);
}

fn duchess_phantom_clear(world_chr_man: &mut WorldChrMan) {
    DUCHESS_PHANTOM_ACTIVE.store(false, Ordering::Relaxed);
    let Ok(mut state) = DUCHESS_PHANTOMS.lock() else { return };
    let ghosts = std::mem::take(&mut state.ghosts);
    state.tracks.clear();
    let stale = state.generation != revenant_cleanup::generation();
    drop(state);
    if stale {
        return; // the session changed since these were bound: never touch them
    }
    let now = Instant::now();
    for ghost in &ghosts {
        release_duchess_phantom(world_chr_man, ghost, "cleared (role changed or not the Duchess)", now);
    }
}

#[cfg(test)]
mod duchess_phantom_tests {
    use super::*;

    #[test]
    fn due_range_applies_each_sample_once_in_order() {
        let times = [0.0, 0.016, 0.033, 0.05, 0.066];
        assert_eq!(duchess_phantom_due_range(&times, 0, 0.0), 0..1);
        assert_eq!(duchess_phantom_due_range(&times, 1, 0.0), 1..1);
        // A long frame keeps the skipped samples (their fired events) in order.
        assert_eq!(duchess_phantom_due_range(&times, 1, 0.04), 1..3);
        assert_eq!(duchess_phantom_due_range(&times, 3, 10.0), 3..5);
        assert_eq!(duchess_phantom_due_range(&times, 5, 10.0), 5..5);
    }

    #[test]
    fn nr_timings_and_neutral_team_are_kept() {
        assert_eq!(DUCHESS_PHANTOM_WINDOW_SECONDS, 3.0);
        assert_eq!(DUCHESS_PHANTOM_FADE_SECONDS, 0.55);
        assert_eq!(DUCHESS_PHANTOM_MAX, 5);
        assert_eq!(DUCHESS_PHANTOM_TEAM_TYPE, 5);
        assert_eq!(DUCHESS_PHANTOM_TEAM_NEUTRAL_LOCAL, 0);
        assert_eq!(std::mem::size_of::<DuchessBehaviorSyncState>(), 0x150);
        // The capture writes up to +0x14E (state count); the buffer must cover it.
        assert!(std::mem::size_of::<DuchessBehaviorSyncState>() > 0x14e);
    }

    #[test]
    fn anim_match_window_covers_current_and_recent_samples() {
        assert_eq!(duchess_phantom_match_window(0), 0..1);
        assert_eq!(duchess_phantom_match_window(3), 0..4);
        assert_eq!(duchess_phantom_match_window(100), 94..101);
    }

    #[test]
    fn b57_gate_and_look_offsets() {
        // Receiver precondition 0x423780: sync+0x10; vfx module +0xB8, override +0x44; ChrIns+0x540 (2.7.2).
        assert_eq!(ER_272_BEH_SYNC_HKB_OFFSET, 0x10);
        assert_eq!(ER_272_MODULES_VFX_OFFSET, 0xB8);
        assert_eq!(ER_272_VFX_PHANTOM_ID_OFFSET, 0x44);
        assert_eq!(CHR_PHANTOM_OVERRIDE_117_OFFSET, 0x540);
        assert_eq!(DUCHESS_PHANTOM_PARAM_ID, 370);
    }

    #[test]
    fn b58_render_group_fields_match_the_engine_and_fsrs() {
        // ER 2.7.2 0x3fc181 lea r8,[rdi+0x25C]; 0x3fc16b mov rcx,[rdi+0x48]; flags byte +0x1C4 (bit 3 / bit 4).
        assert_eq!(CHR_RENDER_MASK_OFFSET, 0x25C);
        assert_eq!(CHR_MAP_INFO_OFFSET, 0x48);
        assert_eq!(CHR_FLAGS_OFFSET, 0x1C4);
        // fsrs: base_transparency 0x24C (native fade reads [rcx+0x24C]), modifier 0x250, unk254 [8], mask at 0x25C.
        assert_eq!(std::mem::offset_of!(ChrIns, base_transparency), 0x24C);
        assert_eq!(std::mem::offset_of!(ChrIns, render_group_mask), CHR_RENDER_MASK_OFFSET);
        assert_eq!(std::mem::offset_of!(ChrIns, chr_flags1c4), CHR_FLAGS_OFFSET);
        // Odd presses (index 0, 2, ...) keep the network anim id write (B53-B59), even presses drop it.
        assert!(DUCHESS_PHANTOM_ALTERNATE_FLAGS);
        // B60 trace: the havok proxy follows the 0x91 request flag, the two ground flags and 4 padding bytes.
        assert_eq!(std::mem::offset_of!(eldenring::cs::CSChrPhysicsModule, chr_proxy_pos_update_requested) + 7, PHYSICS_CHR_PROXY_OFFSET);
        assert_eq!(std::mem::offset_of!(eldenring::cs::CSChrPhysicsModule, position), 0x70);
    }

    #[test]
    fn b64_clones_use_v4_and_facing_is_measured() {
        use eldenring::rotation::Quaternion;
        assert_eq!(DUCHESS_PHANTOM_V4, 1);
        assert_eq!(std::mem::offset_of!(eldenring::cs::CSChrPhysicsModule, chr_proxy_pos_update_requested), 0x91);
        let id = Quaternion(0.0, 0.0, 0.0, 1.0);
        let s = std::f32::consts::FRAC_1_SQRT_2;
        assert!(duchess_phantom_angle_deg(id, id).abs() < 0.1);
        assert!(duchess_phantom_angle_deg(id, Quaternion(0.0, 0.0, 0.0, -1.0)).abs() < 0.1);
        assert!((duchess_phantom_angle_deg(id, Quaternion(0.0, s, 0.0, s)) - 90.0).abs() < 0.1);
    }
}
