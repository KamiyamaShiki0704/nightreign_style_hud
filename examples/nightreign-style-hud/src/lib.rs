use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void};
use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::sync::{
    LazyLock, Mutex, Once,
    atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

use eldenring::{
    cs::{
        AtkParam_Npc, AtkParam_Pc, BuddyParam, BuddyStoneParam, BulletSpawnData, CSBulletManager,
        CSCamExt, CSCamera, CSFeManHudState, CSFeManImp, CSHavokMan, CSNowLoadingHelper, CSSessionManager,
        CSTaskGroupIndex, CSTaskImp, CSWindowImp, ChrDebugSpawnRequest, ChrIns, ChrInsExt, ChrType,
        EnemyIns, FieldInsHandle, FieldInsType, GameDataMan, GameMan, LockCamParam, NpcParam,
        NpcThinkParam, PlayerIns, SoloParamRepository, SpEffectParam, WorldChrMan,
        bullet_spawn_rva,
    },
    fd4::FD4TaskData,
    position::{DirectionalVector, HavokPosition, PositionDelta},
    util::system::wait_for_system_init,
};
use fromsoftware_shared::{FromStatic, SharedTaskImpExt, Superclass, program::Program};
use hudhook::windows::Win32::Foundation::HINSTANCE;
use hudhook::{
    ImguiRenderLoop, RenderContext,
    hooks::dx12::ImguiDx12Hooks,
    imgui::{Context, ImColor32, TextureId, Ui, sys},
};
use image::io::Reader as ImageReader;
use pelite::pe64::{Pe, PeObject};

// Native implementation pinned from ER_Summon 01491ed; see retirement design.
#[allow(dead_code)]
mod chr_lifecycle;
mod loading_state;
// Transplantation feat-nr-nightfarers-to-er: ERNativeUI skill/ultimate buttons.
mod nightfarer_input;
mod key_conflict;
mod input_device;
// Generated NR skill/ultimate request windows of the ported hero animations (gen_nr_skill_windows.py).
mod nr_skill_windows;
mod nr_weapon_windows;
mod nr_justguard_poise;
mod retirement;
mod revenant_cleanup;
// Transplantation feat-nr-nightfarers-to-er: Revenant family names in the game language (NR CL_MenuText 332001-332003).
mod revenant_family_names;
#[cfg(test)]
mod revenant_cleanup_tests;

fn log_line(message: impl std::fmt::Display) {
    revenant_cleanup::log(message);
}

// Transplantation B71: CPU time of the game-side hooks and tasks (nightfarer_debug.ini perf=1).
include!("hook_perf.rs");
include!("runtime_layout.rs");
include!("received_direction.rs");
include!("damage.rs");
// Transplantation feat-nr-nightfarers-to-er: hookshot steering inside the camera-directed position hook.
include!("hookshot_steer.rs");
include!("nightfarer_slots.rs");
// Transplantation feat-nr-nightfarers-to-er: Executor DemonSword-stance moveset (motion category 278 while 707060 is on).
include!("executor_moveset.rs");
include!("hero_models.rs");
include!("nr_fookshot.rs");
include!("claw_tip.rs");
include!("claw_chain.rs");
include!("bullet_asset_anim.rs");
include!("duchess_vanish.rs");
include!("duchess_phantom.rs");
include!("nr_blinkstake.rs");
include!("nr_velocity.rs");
// Transplantation B92: NR wall jump / ledge climb engine inputs (env 710/711, ContactWallAngle).
include!("nr_walljump.rs");
include!("nr_walkkey.rs");
include!("hud.rs");
include!("roles.rs");
include!("relics.rs");
include!("ironeye_ult_poison.rs");
include!("executor_deflect.rs");
include!("state.rs");
include!("runtime.rs");
// Transplantation B68: multiplayer (Seamless Co-op) guards.
include!("coop.rs");
include!("icons.rs");
include!("draw.rs");
