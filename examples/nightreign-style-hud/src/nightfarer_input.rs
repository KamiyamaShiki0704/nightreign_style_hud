//! Nightfarer skill / ultimate buttons (Transplantation feat-nr-nightfarers-to-er, SPEC-NR-101).
//!
//! Registers two rebindable actions with ERNativeUI (they appear in the game's own Button Settings
//! and Keyboard/Mouse Settings), and turns them into player SpEffects that the HKS module
//! `Module/Nightfarer.lua` reads:
//!   884001 skill pressed (short pulse)   884002 skill held
//!   884011 ultimate pressed (short pulse) 884012 ultimate held
//! ERNativeUI only reports the released->pressed edge (on its worker thread), so "held" is polled
//! here from the currently bound keyboard key / mouse button / XInput button. Player assignments
//! are saved next to this DLL in `nightfarer_bindings.ini` and restored at startup.
//! ERNativeUI accepts registrations only during the first seconds after launch, so registration
//! runs on its own thread started from DllMain, not after game-system init.
//!
//! build.md B88 controller chords (user 2026-12-06: every pad button is taken by the game): a third action
//! "组合键（手柄，按住）" holds the pad modifier (default Y). While it is bound, the controller slots of the skill /
//! ultimate (default RT / LT) count only as "hold the modifier, then press the button"; the chord is detected here from
//! XInput (ERNativeUI reports single buttons only) and the chord button is hidden from the game through a hook on
//! xinput1_4 XInputGetState(/Ex), so the game does not also run its own action (e.g. RT heavy attack). Our own reads
//! bypass that hook. Keyboard / mouse bindings are unchanged.

use std::ffi::c_void;
use std::path::PathBuf;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, Once};
use std::time::Duration;

const SP_INPUT: [(i32, i32); 2] = [(884001, 884002), (884011, 884012)];
const PRESS_PULSE_FRAMES: u32 = 6;
/// NR env(1106, SKILL/ULTRA) (nightreign.exe 0x3e91a0, Saved/.../20261119-skill-windows): in a stay state a fresh
/// press is a request at once; otherwise a press counts only if the input window (JT 106) is open when it is made,
/// and becomes a request once the cancel window (JT 104) opens. NR keeps a queued press until the next action runs
/// (ResetRequest); this caps it as a safety net.
const PRESS_QUEUE_FRAMES: u32 = 120;
/// Players carrying one of these markers (880000 + 100 * n) are nightfarers.
const ROLE_MARKER_BASE: i32 = 880000;
/// NR Duchess Restage runs from the global Update (ExecDejavu), outside the TAE windows.
const DUCHESS_ROLE: i32 = 880300;
/// Executor beast hold state: NR reads the ultimate re-press in the beast's own script (c9997 ExecUltEnd); here the
/// c0000 HKS sends the ERDemonBeast revert request, so the press must pass while 670010 plays or 707115 is on.
const EXECUTOR_ROLE: i32 = 880700;
const EXECUTOR_BEAST_HOLD_ANIM: i32 = 670010;
const EXECUTOR_BEAST_SP: i32 = 707115;

// ---------------------------------------------------------------- ERNativeUI C ABI (erui.h 1.3)
const ERUI_API_VERSION_1_3: u32 = (1 << 16) | 3;
const ERUI_API_SIZE: u32 = 16 + 46 * 8;
const ERUI_CAP_INPUT_BINDINGS: u64 = 1 << 14;
const SLOT_ABSENT: u32 = 0;
const SLOT_UNBOUND: u32 = 1;
const SLOT_BOUND: u32 = 2;
const KEY_DIGIT_7: u32 = 7;
const KEY_DIGIT_8: u32 = 8;
/// ERNativeUI controller buttons (key_conflict::game_pad_code): face north = Y/triangle, L2/R2 = LT/RT.
const PAD_Y: u32 = 8;
const PAD_LT: u32 = 11;
const PAD_RT: u32 = 12;
/// Actions: 0 skill, 1 ultimate, 2 pad chord modifier.
const ACTION_COUNT: usize = 3;
const MODIFIER: usize = 2;
// function-table indices (order of ERUI_Api function pointers)
const FN_REGISTER_PROVIDER: usize = 0;
const FN_COMMIT_PROVIDER: usize = 8;
const FN_ADD_INPUT_SECTION: usize = 21;
const FN_ADD_INPUT_ACTION: usize = 22;
const FN_SET_ASSIGNMENTS_CHANGED_HANDLER: usize = 23;
const FN_SET_ACTION_INPUTS: usize = 24;
const FN_GET_ACTION_INPUTS: usize = 25;
const FN_ENQUEUE_ALERT: usize = 12;
// build.md B80 key conflicts (key_conflict.rs): ERUI_AssignmentChangeReason / ERUI_InputDevices / alert layout
const ASSIGNMENT_PLAYER: u32 = 1;
const DEVICE_CONTROLLER: u32 = 1;
const DEVICE_KEYBOARD: u32 = 2;
const DEVICE_MOUSE: u32 = 4;
const ALERT_BUTTONS_OK: u32 = 0;
const ALERT_PLACEMENT_CENTER: u32 = 1;

#[repr(C)]
struct ErUiApi {
    size: u32,
    api_version: u32,
    capabilities: u64,
    fns: [usize; 46],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct StringView {
    data: *const u8,
    length: u32,
    reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Utf16View {
    data: *const u16,
    length: u32,
    reserved: u32,
}

#[repr(C)]
struct ProviderDesc {
    size: u32,
    api_version: u32,
    flags: u32,
    root_priority: i32,
    owner_module: *mut c_void,
    provider_id: StringView,
    display_name: Utf16View,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Slot {
    state: u32,
    input: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct ActionInputs {
    size: u32,
    flags: u32,
    controller: Slot,
    keyboard: Slot,
    mouse: Slot,
    reserved: [u32; 2],
}

#[repr(C)]
struct InputSectionDesc {
    size: u32,
    flags: u32,
    label: Utf16View,
    reserved: [u32; 2],
}

type ActivatedCallback = unsafe extern "C" fn(*mut c_void, *const ActivatedContext);
type AssignmentsCallback = unsafe extern "C" fn(*mut c_void, *const AssignmentsChangedContext);

#[repr(C)]
struct InputActionDesc {
    size: u32,
    flags: u32,
    action_id: StringView,
    label: Utf16View,
    default_inputs: ActionInputs,
    activated_callback: Option<ActivatedCallback>,
    user_data: *mut c_void,
    reserved: [u32; 2],
}

#[repr(C)]
struct ActivatedContext {
    size: u32,
    flags: u32,
    provider: u64,
    action: u64,
    devices: u32,
    reserved: u32,
}

#[repr(C)]
struct AssignmentChange {
    size: u32,
    flags: u32,
    action: u64,
    action_id: StringView,
    previous: ActionInputs,
    current: ActionInputs,
    reason: u32,
    changed_devices: u32,
    reserved: [u32; 2],
}

#[repr(C)]
struct AssignmentsChangedContext {
    size: u32,
    flags: u32,
    provider: u64,
    changes: *const AssignmentChange,
    change_count: u32,
    reserved: u32,
}

#[repr(C)]
struct AssignmentsChangedHandlerDesc {
    size: u32,
    flags: u32,
    callback: Option<AssignmentsCallback>,
    user_data: *mut c_void,
    reserved: [u32; 2],
}

const _: () = assert!(std::mem::size_of::<ActionInputs>() == 40);
const _: () = assert!(std::mem::size_of::<InputActionDesc>() == 104);
const _: () = assert!(std::mem::size_of::<ProviderDesc>() == 56);
const _: () = assert!(std::mem::size_of::<AssignmentChange>() == 128);
const _: () = assert!(std::mem::size_of::<ErUiApi>() == ERUI_API_SIZE as usize);

#[repr(C)]
struct AlertDesc {
    size: u32,
    flags: u32,
    message: Utf16View,
    callback: usize,
    user_data: *mut c_void,
    buttons: u32,
    placement: u32,
}
const _: () = assert!(std::mem::size_of::<AlertDesc>() == 48);

// ---------------------------------------------------------------- Win32
#[repr(C)]
#[derive(Default)]
struct XInputGamepad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumbs: [i16; 4],
}

#[repr(C)]
#[derive(Default)]
struct XInputState {
    packet: u32,
    gamepad: XInputGamepad,
}

type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetModuleFileNameW(module: *mut c_void, buffer: *mut u16, size: u32) -> u32;
    fn GetCurrentProcessId() -> u32;
    fn VirtualProtect(address: *mut c_void, size: usize, protect: u32, old: *mut u32) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetAsyncKeyState(vk: i32) -> i16;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---------------------------------------------------------------- shared state
struct Registered {
    get_action_inputs: unsafe extern "C" fn(u64, u64, *mut ActionInputs) -> u32,
    set_action_inputs: unsafe extern "C" fn(u64, u64, *const ActionInputs) -> u32,
    enqueue_alert: Option<unsafe extern "C" fn(u64, *const AlertDesc) -> u32>,
    provider: u64,
    actions: [u64; ACTION_COUNT],
}

static REGISTERED: Mutex<Option<Registered>> = Mutex::new(None);
static PRESSED: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
/// ERUI devices of the presses since the last frame (bit 1 controller, 2 keyboard, 4 mouse).
static PRESSED_DEVICES: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
/// Chord set-up the XInput hook applies (written each frame by update_player): enabled, modifier, chord buttons.
static CHORD_ENABLED: AtomicBool = AtomicBool::new(false);
static CHORD_MODIFIER: AtomicU32 = AtomicU32::new(0);
static CHORD_BUTTONS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
/// The hook's own latch: a chord button stays hidden until released even if the modifier is let go first.
static CHORD_HIDDEN_LATCH: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
static XINPUT_HOOKED: Once = Once::new();
static XINPUT_GAME_CALLS: AtomicU64 = AtomicU64::new(0);
static XINPUT_HIDDEN: AtomicU64 = AtomicU64::new(0);
thread_local! {
    /// Set around our own XInput reads so the hook returns the real state.
    static XINPUT_BYPASS: Cell<bool> = const { Cell::new(false) };
}
static BINDINGS: Mutex<[ActionInputs; ACTION_COUNT]> = Mutex::new([ActionInputs {
    size: 0,
    flags: 0,
    controller: Slot { state: 0, input: 0 },
    keyboard: Slot { state: 0, input: 0 },
    mouse: Slot { state: 0, input: 0 },
    reserved: [0; 2],
}; ACTION_COUNT]);
static MODULE: AtomicUsize = AtomicUsize::new(0);
static XINPUT: AtomicUsize = AtomicUsize::new(0);
/// Frame from which an empty controller slot is polled again (about 2 s at 60 fps).
static XINPUT_RETRY_FRAME: AtomicU64 = AtomicU64::new(0);
const XINPUT_RETRY_INTERVAL_FRAMES: u64 = 120;
static FRAME: AtomicU64 = AtomicU64::new(0);
/// build.md B58: raw skill press edges of a nightfarer with the game focused (ERNativeUI), window gate or not. The
/// Undertaker trance ends on a new edge (state.rs) instead of the HKS hold level.
static SKILL_PRESS_EDGES: AtomicU64 = AtomicU64::new(0);

pub fn skill_press_edges() -> u64 {
    SKILL_PRESS_EDGES.load(Ordering::Relaxed)
}

/// Frames counted by update_player (diagnostic time base for the Undertaker trance lines).
pub fn frame() -> u64 {
    FRAME.load(Ordering::Relaxed)
}

/// build.md B58 diagnostic: Undertaker skill hold edges with the frame number (the HKS saw the hold come back without a
/// press edge in the 2026-11-20 test).
const UNDERTAKER_ROLE: i32 = 880900;
static HOLD_DIAG: AtomicU64 = AtomicU64::new(0);
/// build.md B88: the Guardian hold budget (NR env 375) is spent; the ultimate hold marker reads as released so the
/// HKS leaves DragoonJumpLandLoop for LandEnd.
static ULTIMATE_HOLD_BLOCKED: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_ultimate_hold_blocked(blocked: bool) {
    ULTIMATE_HOLD_BLOCKED.store(blocked, Ordering::Relaxed);
}
static START: Once = Once::new();
static STATUS: Mutex<String> = Mutex::new(String::new());

fn set_status(text: impl Into<String>) {
    let text = text.into();
    crate::log_line(format!("[nightfarer] {text}"));
    if let Ok(mut s) = STATUS.lock() {
        *s = text;
    }
}

/// One-line registration status for logs / debug overlays.
#[allow(dead_code)]
pub fn status() -> String {
    STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

/// Called from DllMain (process attach). Spawns the registration thread once.
pub fn start(module: usize) {
    START.call_once(|| {
        MODULE.store(module, Ordering::Relaxed);
        std::thread::spawn(|| {
            if let Err(error) = register() {
                set_status(format!("ERNativeUI input unavailable: {error}"));
            }
        });
    });
}

fn bindings_path() -> Option<PathBuf> {
    let module = MODULE.load(Ordering::Relaxed) as *mut c_void;
    let mut buffer = [0u16; 1024];
    let len = unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if len == 0 {
        return None;
    }
    let path = PathBuf::from(String::from_utf16_lossy(&buffer[..len]));
    Some(path.with_file_name("nightfarer_bindings.ini"))
}

fn encode(inputs: &ActionInputs) -> String {
    format!(
        "{},{},{},{},{},{}",
        inputs.controller.state, inputs.controller.input, inputs.keyboard.state, inputs.keyboard.input,
        inputs.mouse.state, inputs.mouse.input
    )
}

fn decode(text: &str) -> Option<ActionInputs> {
    let v: Vec<u32> = text.trim().split(',').map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    (v.len() == 6).then(|| ActionInputs {
        size: 40,
        controller: Slot { state: v[0], input: v[1] },
        keyboard: Slot { state: v[2], input: v[3] },
        mouse: Slot { state: v[4], input: v[5] },
        ..Default::default()
    })
}

fn load_saved() -> [Option<ActionInputs>; ACTION_COUNT] {
    let mut out = [None, None, None];
    let Some(path) = bindings_path() else { return out };
    let Ok(text) = std::fs::read_to_string(path) else { return out };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("skill=") {
            out[0] = decode(rest);
        } else if let Some(rest) = line.strip_prefix("ultimate=") {
            out[1] = decode(rest);
        } else if let Some(rest) = line.strip_prefix("modifier=") {
            out[MODIFIER] = decode(rest);
        }
    }
    // B88: a file from before the pad chord has no modifier line and the pad slots unbound (no free pad button
    // then); give those slots the new chord defaults RT / LT instead of restoring "unbound".
    if out[MODIFIER].is_none() {
        for (k, pad) in [(0, PAD_RT), (1, PAD_LT)] {
            if let Some(inputs) = out[k].as_mut() {
                if inputs.controller.state == SLOT_UNBOUND {
                    inputs.controller = Slot { state: SLOT_BOUND, input: pad };
                }
            }
        }
    }
    out
}

fn save_current() {
    let Some(path) = bindings_path() else { return };
    let Ok(b) = BINDINGS.lock() else { return };
    let text = format!(
        "; Nightfarer skill/ultimate bindings (controller state,input,keyboard state,input,mouse state,input)\n; modifier = pad chord modifier (held), only its controller slot is used\nskill={}\nultimate={}\nmodifier={}\n",
        encode(&b[0]),
        encode(&b[1]),
        encode(&b[MODIFIER])
    );
    let _ = std::fs::write(path, text);
}

fn refresh_bindings() {
    let Ok(reg) = REGISTERED.lock() else { return };
    let Some(reg) = reg.as_ref() else { return };
    let mut fresh = [ActionInputs::default(); ACTION_COUNT];
    for (i, action) in reg.actions.iter().enumerate() {
        fresh[i].size = 40;
        if unsafe { (reg.get_action_inputs)(reg.provider, *action, &mut fresh[i]) } != 0 {
            return;
        }
    }
    if let Ok(mut b) = BINDINGS.lock() {
        *b = fresh;
    }
}

unsafe extern "C" fn on_activated(user_data: *mut c_void, context: *const ActivatedContext) {
    let index = user_data as usize;
    if index < 2 {
        let mut devices = unsafe { context.as_ref() }.map_or(DEVICE_CONTROLLER | DEVICE_KEYBOARD | DEVICE_MOUSE, |c| c.devices);
        if CHORD_ENABLED.load(Ordering::Acquire) {
            // B88: with a pad modifier the pad press comes from the chord detection in update_player
            devices &= !DEVICE_CONTROLLER;
            if devices == 0 {
                return;
            }
        }
        PRESSED_DEVICES[index].fetch_or(devices, Ordering::AcqRel);
        PRESSED[index].store(true, Ordering::Release);
    }
}

unsafe extern "C" fn on_assignments_changed(_: *mut c_void, context: *const AssignmentsChangedContext) {
    // Runs on the ERNativeUI worker; snapshots are complete after the change.
    let reverts = unsafe { conflicting_assignments(context) };
    refresh_bindings();
    if reverts.is_empty() {
        save_current();
        return;
    }
    // Still inside ERNativeUI's own callback: put the old inputs back from another thread a moment later.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        apply_reverts(&reverts);
    });
}

const ACTION_LABELS: [&str; ACTION_COUNT] = ["技能", "绝招", "组合键"];

/// A player assignment that was refused: the action, the device slot to restore, and why.
struct Revert {
    action: usize,
    device: u32,
    previous: Slot,
    reason: String,
}

/// build.md B80 (user 2026-11-26: refuse a duplicate when it is assigned): player assignments of the skill /
/// ultimate whose new input one of the game's configurable actions (key_conflict.rs) or the other nightfarer action
/// already uses.
unsafe fn conflicting_assignments(context: *const AssignmentsChangedContext) -> Vec<Revert> {
    let mut out = Vec::new();
    let Some(context) = (unsafe { context.as_ref() }) else { return out };
    if context.changes.is_null() || context.change_count == 0 {
        return out;
    }
    let actions = match REGISTERED.lock() {
        Ok(reg) => match reg.as_ref() {
            Some(reg) => reg.actions,
            None => return out,
        },
        Err(_) => return out,
    };
    let before = BINDINGS.lock().map(|b| *b).unwrap_or_default();
    let changes = unsafe { std::slice::from_raw_parts(context.changes, context.change_count as usize) };
    let mut game: Option<Option<[crate::key_conflict::KeyConfigEntry; crate::key_conflict::KEY_CONFIG_ENTRY_COUNT]>> = None;
    for change in changes {
        if change.reason != ASSIGNMENT_PLAYER {
            continue;
        }
        let Some(index) = actions.iter().position(|&a| a == change.action) else { continue };
        if index == MODIFIER {
            // the chord modifier is meant to be a button the game also uses (it is only held)
            continue;
        }
        let other = before[1 - index];
        // with a pad modifier the controller slot is a chord: the game's own use of the button does not conflict
        let pad_chord = before[MODIFIER].controller.state == SLOT_BOUND;
        let slots = [
            (DEVICE_CONTROLLER, crate::key_conflict::Device::Controller, change.current.controller, change.previous.controller, other.controller),
            (DEVICE_KEYBOARD, crate::key_conflict::Device::Keyboard, change.current.keyboard, change.previous.keyboard, other.keyboard),
            (DEVICE_MOUSE, crate::key_conflict::Device::Mouse, change.current.mouse, change.previous.mouse, other.mouse),
        ];
        for (bit, device, slot, previous, other_slot) in slots {
            if change.changed_devices & bit == 0 || slot.state != SLOT_BOUND {
                continue;
            }
            let config = game.get_or_insert_with(|| {
                let config = crate::key_conflict::read_game_key_config();
                if let Some(c) = config.as_ref() {
                    // diagnostic: {pad, kbMod, kb, msMod, ms} per KeyAssignMenuItemParam.key (field order check)
                    let list: Vec<String> = c.iter().enumerate().map(|(i, e)| format!("{i}:{e:?}")).collect();
                    crate::log_line(format!("[nightfarer] game key config: {}", list.join(" ")));
                }
                if config.is_none() {
                    crate::log_line(
                        "[nightfarer] key conflict: game key configuration not readable, checking the two actions only".to_string(),
                    );
                }
                config
            });
            let reason = config
                .as_ref()
                .filter(|_| !(pad_chord && bit == DEVICE_CONTROLLER))
                .and_then(|c| crate::key_conflict::conflicting_action(c, device, slot.input))
                .map(|name| format!("游戏操作「{name}」"))
                .or_else(|| {
                    (other_slot.state == SLOT_BOUND && other_slot.input == slot.input)
                        .then(|| format!("渡夜者「{}」", ACTION_LABELS[1 - index]))
                });
            if let Some(reason) = reason {
                crate::log_line(format!(
                    "[nightfarer] key conflict: {} {device:?} input {} is used by {reason}; restoring {:?}",
                    ACTION_LABELS[index], slot.input, previous
                ));
                out.push(Revert { action: index, device: bit, previous, reason });
            }
        }
    }
    out
}

fn apply_reverts(reverts: &[Revert]) {
    let (provider, actions, set_inputs, alert) = match REGISTERED.lock() {
        Ok(reg) => match reg.as_ref() {
            Some(reg) => (reg.provider, reg.actions, reg.set_action_inputs, reg.enqueue_alert),
            None => return,
        },
        Err(_) => return,
    };
    for revert in reverts {
        let absent = Slot { state: 0, input: 0 };
        let inputs = ActionInputs {
            size: 40,
            controller: if revert.device == DEVICE_CONTROLLER { revert.previous } else { absent },
            keyboard: if revert.device == DEVICE_KEYBOARD { revert.previous } else { absent },
            mouse: if revert.device == DEVICE_MOUSE { revert.previous } else { absent },
            ..Default::default()
        };
        let r = unsafe { set_inputs(provider, actions[revert.action], &inputs) };
        if r != 0 {
            crate::log_line(format!("[nightfarer] key conflict: restoring {} failed: {r}", ACTION_LABELS[revert.action]));
        }
    }
    refresh_bindings();
    save_current();
    if let (Some(alert), Some(first)) = (alert, reverts.first()) {
        let text = wide(&format!(
            "「{}」不能使用这个按键：已被{}占用。\n已恢复原来的按键，请换一个按键。",
            ACTION_LABELS[first.action], first.reason
        ));
        let desc = AlertDesc {
            size: std::mem::size_of::<AlertDesc>() as u32,
            flags: 0,
            message: Utf16View { data: text.as_ptr(), length: (text.len() - 1) as u32, reserved: 0 },
            callback: 0,
            user_data: std::ptr::null_mut(),
            buttons: ALERT_BUTTONS_OK,
            placement: ALERT_PLACEMENT_CENTER,
        };
        let r = unsafe { alert(provider, &desc) };
        if r != 0 {
            crate::log_line(format!("[nightfarer] key conflict: alert failed: {r}"));
        }
    }
}

fn register() -> Result<(), String> {
    let name = wide("ERNativeUI.dll");
    let mut module = std::ptr::null_mut();
    for _ in 0..80 {
        module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if !module.is_null() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if module.is_null() {
        return Err("ERNativeUI.dll is not loaded (load it before nightreign_style_hud)".into());
    }
    let get_api = unsafe { GetProcAddress(module, c"ERUI_GetApi".as_ptr().cast()) };
    if get_api.is_null() {
        return Err("ERUI_GetApi export missing".into());
    }
    let get_api: unsafe extern "C" fn(u32, *mut ErUiApi) -> u32 = unsafe { std::mem::transmute(get_api) };
    // ERUI_GetApi is the handshake: retry ERUI_HOST_NOT_READY (2) every 25 ms with a fresh table,
    // as the official C++ wrapper does (first attempt at DLL load returned 2, 2026-11-17 test).
    const HOST_NOT_READY: u32 = 2;
    let mut api;
    let mut attempts = 0u32;
    loop {
        api = ErUiApi { size: ERUI_API_SIZE, api_version: 0, capabilities: 0, fns: [0; 46] };
        let result = unsafe { get_api(ERUI_API_VERSION_1_3, &mut api) };
        attempts += 1;
        if result == 0 {
            break;
        }
        if result != HOST_NOT_READY || attempts >= 1200 {
            return Err(format!("ERUI_GetApi failed: {result} after {attempts} attempts"));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if api.fns.iter().take(FN_GET_ACTION_INPUTS + 1).any(|&f| f == 0) {
        return Err("ERNativeUI returned an incomplete API 1.3 table".into());
    }
    set_status(format!("ERNativeUI connected after {attempts} attempt(s)"));
    if api.capabilities & ERUI_CAP_INPUT_BINDINGS == 0 {
        return Err("host has no input-binding capability".into());
    }
    unsafe {
        let register_provider: unsafe extern "C" fn(*const ProviderDesc, *mut u64, *mut u64) -> u32 =
            std::mem::transmute(api.fns[FN_REGISTER_PROVIDER]);
        let commit: unsafe extern "C" fn(u64) -> u32 = std::mem::transmute(api.fns[FN_COMMIT_PROVIDER]);
        let add_section: unsafe extern "C" fn(u64, *const InputSectionDesc, *mut u64) -> u32 =
            std::mem::transmute(api.fns[FN_ADD_INPUT_SECTION]);
        let add_action: unsafe extern "C" fn(u64, u64, *const InputActionDesc, *mut u64) -> u32 =
            std::mem::transmute(api.fns[FN_ADD_INPUT_ACTION]);
        let set_handler: unsafe extern "C" fn(u64, *const AssignmentsChangedHandlerDesc) -> u32 =
            std::mem::transmute(api.fns[FN_SET_ASSIGNMENTS_CHANGED_HANDLER]);
        let set_inputs: unsafe extern "C" fn(u64, u64, *const ActionInputs) -> u32 =
            std::mem::transmute(api.fns[FN_SET_ACTION_INPUTS]);
        let get_inputs: unsafe extern "C" fn(u64, u64, *mut ActionInputs) -> u32 =
            std::mem::transmute(api.fns[FN_GET_ACTION_INPUTS]);

        let provider_id = b"goldenage.nightfarer";
        let display = wide("渡夜者");
        let desc = ProviderDesc {
            size: std::mem::size_of::<ProviderDesc>() as u32,
            api_version: ERUI_API_VERSION_1_3,
            flags: 0,
            root_priority: 200,
            owner_module: MODULE.load(Ordering::Relaxed) as *mut c_void,
            provider_id: StringView { data: provider_id.as_ptr(), length: provider_id.len() as u32, reserved: 0 },
            display_name: Utf16View { data: display.as_ptr(), length: (display.len() - 1) as u32, reserved: 0 },
        };
        let (mut provider, mut root) = (0u64, 0u64);
        let r = register_provider(&desc, &mut provider, &mut root);
        if r != 0 {
            return Err(format!("register_provider failed: {r}"));
        }
        let section_label = wide("渡夜者");
        let section_desc = InputSectionDesc {
            size: std::mem::size_of::<InputSectionDesc>() as u32,
            flags: 0,
            label: Utf16View { data: section_label.as_ptr(), length: (section_label.len() - 1) as u32, reserved: 0 },
            reserved: [0; 2],
        };
        let mut section = 0u64;
        let r = add_section(provider, &section_desc, &mut section);
        if r != 0 {
            return Err(format!("add_input_section failed: {r}"));
        }
        let saved = load_saved();
        // (id, label, keyboard default, controller default); B88: pad defaults are the chord Y + RT / Y + LT
        let specs: [(&[u8], &str, Option<u32>, u32); ACTION_COUNT] = [
            (b"skill", "技能", Some(KEY_DIGIT_7), PAD_RT),
            (b"ultimate", "绝招", Some(KEY_DIGIT_8), PAD_LT),
            (b"pad_modifier", "组合键（手柄，按住）", None, PAD_Y),
        ];
        let mut actions = [0u64; ACTION_COUNT];
        for (i, (id, label, key, pad)) in specs.iter().enumerate() {
            let label = wide(label);
            // B88: the pad modifier declares only its controller slot (ABSENT keyboard/mouse = no row on the
            // Keyboard/Mouse Settings page, ERNativeUI input-bindings guide "Controller only")
            let pc_slot = |state| if i == MODIFIER { Slot { state: SLOT_ABSENT, input: 0 } } else { Slot { state, input: 0 } };
            let defaults = ActionInputs {
                size: 40,
                controller: Slot { state: SLOT_BOUND, input: *pad },
                keyboard: match key {
                    Some(key) => Slot { state: SLOT_BOUND, input: *key },
                    None => pc_slot(SLOT_UNBOUND),
                },
                mouse: pc_slot(SLOT_UNBOUND),
                ..Default::default()
            };
            let action_desc = InputActionDesc {
                size: std::mem::size_of::<InputActionDesc>() as u32,
                flags: 0,
                action_id: StringView { data: id.as_ptr(), length: id.len() as u32, reserved: 0 },
                label: Utf16View { data: label.as_ptr(), length: (label.len() - 1) as u32, reserved: 0 },
                default_inputs: defaults,
                activated_callback: Some(on_activated),
                user_data: i as *mut c_void,
                reserved: [0; 2],
            };
            let r = add_action(provider, section, &action_desc, &mut actions[i]);
            if r != 0 {
                return Err(format!("add_input_action {i} failed: {r}"));
            }
        }
        let handler = AssignmentsChangedHandlerDesc {
            size: std::mem::size_of::<AssignmentsChangedHandlerDesc>() as u32,
            flags: 0,
            callback: Some(on_assignments_changed),
            user_data: std::ptr::null_mut(),
            reserved: [0; 2],
        };
        let r = set_handler(provider, &handler);
        if r != 0 {
            set_status(format!("assignment handler not set: {r} (bindings will not persist)"));
        }
        let r = commit(provider);
        if r != 0 {
            return Err(format!("commit_provider failed: {r}"));
        }
        let enqueue_alert: Option<unsafe extern "C" fn(u64, *const AlertDesc) -> u32> =
            (api.fns[FN_ENQUEUE_ALERT] != 0).then(|| std::mem::transmute(api.fns[FN_ENQUEUE_ALERT]));
        *REGISTERED.lock().map_err(|_| "lock")? =
            Some(Registered { get_action_inputs: get_inputs, set_action_inputs: set_inputs, enqueue_alert, provider, actions });
        for (i, inputs) in saved.iter().enumerate() {
            if let Some(inputs) = inputs {
                let mut inputs = *inputs;
                if i == MODIFIER {
                    // controller-only action: ABSENT leaves the unsupported slots alone
                    inputs.keyboard = Slot { state: SLOT_ABSENT, input: 0 };
                    inputs.mouse = Slot { state: SLOT_ABSENT, input: 0 };
                }
                let r = set_inputs(provider, actions[i], &inputs);
                if r != 0 {
                    set_status(format!("restoring saved binding {i} failed: {r}"));
                }
            }
        }
    }
    refresh_bindings();
    set_status("registered skill/ultimate/pad-modifier actions");
    Ok(())
}

// ---------------------------------------------------------------- polling
fn vk_for_key(key: u32) -> Option<i32> {
    Some(match key {
        1..=9 => 0x30 + key as i32,  // DIGIT_1..9
        10 => 0x30,                  // DIGIT_0
        11 => 0x08,
        12 => 0x09,
        13 => 0x51, 14 => 0x57, 15 => 0x45, 16 => 0x52, 17 => 0x54, 18 => 0x59, 19 => 0x55, 20 => 0x49, 21 => 0x4F, 22 => 0x50,
        23 => 0x0D,
        24 => 0xA2,
        25 => 0x41, 26 => 0x53, 27 => 0x44, 28 => 0x46, 29 => 0x47, 30 => 0x48, 31 => 0x4A, 32 => 0x4B, 33 => 0x4C,
        34 => 0xA0,
        35 => 0x5A, 36 => 0x58, 37 => 0x43, 38 => 0x56, 39 => 0x42, 40 => 0x4E, 41 => 0x4D,
        42 => 0xA1,
        43 => 0xA4,
        44 => 0x20,
        45 => 0x67, 46 => 0x68, 47 => 0x69, 48 => 0x64, 49 => 0x65, 50 => 0x66, 51 => 0x61, 52 => 0x62, 53 => 0x63, 54 => 0x60,
        55 => 0x0D,
        56 => 0xA3,
        57 => 0xA5,
        58 => 0x24, 59 => 0x26, 60 => 0x21, 61 => 0x25, 62 => 0x27, 63 => 0x23, 64 => 0x28, 65 => 0x22, 66 => 0x2D, 67 => 0x2E,
        68 => 0x6A, 69 => 0x6D, 70 => 0x6B, 71 => 0x6E, 72 => 0x6F,
        _ => return None,
    })
}

fn vk_for_mouse(button: u32) -> Option<i32> {
    match button {
        1 => Some(0x01),
        2 => Some(0x02),
        3 => Some(0x04),
        4 => Some(0x05),
        5 => Some(0x06),
        _ => None, // wheel: press only
    }
}

pub(crate) fn game_has_focus() -> bool {
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid == unsafe { GetCurrentProcessId() }
}

fn xinput_get_state() -> Option<XInputState> {
    let mut f = XINPUT.load(Ordering::Relaxed);
    if f == 0 {
        for dll in ["xinput1_4.dll", "xinput9_1_0.dll"] {
            let name = wide(dll);
            let module = unsafe { LoadLibraryW(name.as_ptr()) };
            if !module.is_null() {
                let proc = unsafe { GetProcAddress(module, c"XInputGetState".as_ptr().cast()) };
                if !proc.is_null() {
                    f = proc as usize;
                    break;
                }
            }
        }
        XINPUT.store(if f == 0 { 1 } else { f }, Ordering::Relaxed);
    }
    if f <= 1 {
        return None;
    }
    let frame = FRAME.load(Ordering::Relaxed);
    if frame < XINPUT_RETRY_FRAME.load(Ordering::Relaxed) {
        return None;
    }
    let get: XInputGetStateFn = unsafe { std::mem::transmute(f) };
    let mut state = XInputState::default();
    XINPUT_BYPASS.with(|b| b.set(true));
    let connected = unsafe { get(0, &mut state) } == 0;
    XINPUT_BYPASS.with(|b| b.set(false));
    if !connected {
        XINPUT_RETRY_FRAME.store(frame + XINPUT_RETRY_INTERVAL_FRAMES, Ordering::Relaxed);
    }
    connected.then_some(state)
}

/// XInput button mask of an ERNativeUI controller button (triggers: 0, see `controller_down`).
fn controller_mask(button: u32) -> u16 {
    match button {
        1 => 0x0001, 2 => 0x0002, 3 => 0x0004, 4 => 0x0008,
        5 => 0x1000, 6 => 0x2000, 7 => 0x4000, 8 => 0x8000,
        9 => 0x0100, 10 => 0x0200, 13 => 0x0040, 14 => 0x0080,
        _ => 0,
    }
}

/// Removes `button` from the state the game sees.
fn hide_button(button: u32, pad: &mut XInputState) {
    match button {
        11 => pad.gamepad.left_trigger = 0,
        12 => pad.gamepad.right_trigger = 0,
        b => pad.gamepad.buttons &= !controller_mask(b),
    }
}

/// One chord step on a raw pad state: a chord button pressed while the modifier is held is hidden (and latched until
/// it is released, even if the modifier is let go first). Returns which chord buttons are hidden now.
fn chord_hide(pad: &mut XInputState, modifier: u32, buttons: [u32; 2], latch: &mut [bool; 2]) -> [bool; 2] {
    let raw = XInputState { packet: pad.packet, gamepad: XInputGamepad { ..pad.gamepad } };
    let modifier_down = controller_down(modifier, &raw);
    for i in 0..2 {
        if buttons[i] == 0 || !controller_down(buttons[i], &raw) {
            latch[i] = false;
            continue;
        }
        if modifier_down {
            latch[i] = true;
        }
        if latch[i] {
            hide_button(buttons[i], pad);
        }
    }
    *latch
}

/// The game's own XInputGetState (imported from XINPUT1_4.dll by ordinal 2; ordinal 3 is vibration), saved when its
/// import-table slot is swapped for `xinput_game_get_state`.
static XINPUT_GAME_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

/// Replaces the game's XInputGetState import: calls the original, then hides chord buttons from the game. Our own
/// reads go through GetProcAddress (the original export) and are not affected.
unsafe extern "system" fn xinput_game_get_state(index: u32, state: *mut XInputState) -> u32 {
    let original = XINPUT_GAME_ORIGINAL.load(Ordering::Acquire);
    if original == 0 {
        return 1167; // ERROR_DEVICE_NOT_CONNECTED
    }
    let get: XInputGetStateFn = unsafe { std::mem::transmute(original) };
    let result = unsafe { get(index, state) };
    if result != 0 || state.is_null() || index != 0 || XINPUT_BYPASS.with(|b| b.get()) || !CHORD_ENABLED.load(Ordering::Acquire) {
        return result;
    }
    XINPUT_GAME_CALLS.fetch_add(1, Ordering::Relaxed);
    let buttons = [CHORD_BUTTONS[0].load(Ordering::Relaxed), CHORD_BUTTONS[1].load(Ordering::Relaxed)];
    let mut latch = [CHORD_HIDDEN_LATCH[0].load(Ordering::Relaxed), CHORD_HIDDEN_LATCH[1].load(Ordering::Relaxed)];
    let hidden = chord_hide(unsafe { &mut *state }, CHORD_MODIFIER.load(Ordering::Relaxed), buttons, &mut latch);
    for i in 0..2 {
        CHORD_HIDDEN_LATCH[i].store(latch[i], Ordering::Relaxed);
    }
    if hidden.iter().any(|&h| h) {
        XINPUT_HIDDEN.fetch_add(1, Ordering::Relaxed);
    }
    result
}

/// build.md B88: the first version patched the code of XInputGetState while the game's input thread was running it
/// (2026-12-06 dump: access violation at XINPUT1_4+0x9a65). Swapping the 8-byte import pointer is a single aligned
/// store and changes no code.
fn install_xinput_hook() {
    XINPUT_HOOKED.call_once(|| {
        let name = wide("xinput1_4.dll");
        let module = unsafe { LoadLibraryW(name.as_ptr()) };
        let export = if module.is_null() { 0 } else { (unsafe { GetProcAddress(module, c"XInputGetState".as_ptr().cast()) }) as usize };
        let exe = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let slot = if export == 0 || exe == 0 { None } else { unsafe { find_import_slot(exe, b"xinput1_4.dll", export) } };
        let Some(slot) = slot else {
            crate::log_line("[nightfarer] pad chord: game import of XInputGetState not found, chord buttons stay visible to the game".to_string());
            return;
        };
        let mut old = 0u32;
        if unsafe { VirtualProtect(slot as *mut c_void, 8, 0x04, &mut old) } == 0 {
            crate::log_line("[nightfarer] pad chord: import slot not writable".to_string());
            return;
        }
        XINPUT_GAME_ORIGINAL.store(export, Ordering::Release);
        let cell = unsafe { &*(slot as *const AtomicUsize) };
        cell.store(xinput_game_get_state as XInputGetStateFn as usize, Ordering::Release);
        unsafe { VirtualProtect(slot as *mut c_void, 8, old, &mut old) };
        crate::log_line(format!("[nightfarer] pad chord: game XInputGetState import at rva 0x{:x} redirected", slot - exe));
    });
}

/// Address of the import-table slot of `dll` in the image at `base` whose resolved value is `target`.
unsafe fn find_import_slot(base: usize, dll: &[u8], target: usize) -> Option<usize> {
    let rd32 = |off: usize| unsafe { std::ptr::read_unaligned((base + off) as *const u32) } as usize;
    let nt = rd32(0x3c);
    let import_rva = rd32(nt + 24 + 0x78);
    if import_rva == 0 {
        return None;
    }
    let mut desc = import_rva;
    loop {
        let name_rva = rd32(desc + 12);
        let first_thunk = rd32(desc + 16);
        if name_rva == 0 || first_thunk == 0 {
            return None;
        }
        let name = unsafe { std::ffi::CStr::from_ptr((base + name_rva) as *const std::ffi::c_char) }.to_bytes();
        if name.eq_ignore_ascii_case(dll) {
            let mut slot = base + first_thunk;
            loop {
                let value = unsafe { std::ptr::read_unaligned(slot as *const usize) };
                if value == 0 {
                    break;
                }
                if value == target {
                    return Some(slot);
                }
                slot += 8;
            }
        }
        desc += 20;
    }
}

/// build.md B93: a game pad code of the key configuration (key_conflict.rs: 2000-2011 buttons, 3000/3001 L2/R2) held
/// on the first XInput pad.
pub(crate) fn game_pad_code_down(code: i32) -> bool {
    let button = match code {
        2000..=2009 => (code - 1999) as u32,
        2010 => 13,
        2011 => 14,
        3000 => 11,
        3001 => 12,
        _ => return false,
    };
    xinput_get_state().is_some_and(|pad| controller_down(button, &pad))
}

fn controller_down(button: u32, pad: &XInputState) -> bool {
    let g = &pad.gamepad;
    let mask = match button {
        1 => 0x0001, 2 => 0x0002, 3 => 0x0004, 4 => 0x0008,
        5 => 0x1000, 6 => 0x2000, 7 => 0x4000, 8 => 0x8000,
        9 => 0x0100, 10 => 0x0200,
        11 => return g.left_trigger > 30,
        12 => return g.right_trigger > 30,
        13 => 0x0040, 14 => 0x0080,
        _ => return false,
    };
    g.buttons & mask != 0
}

fn held(inputs: &ActionInputs, pad: Option<&XInputState>, chord_latched: Option<bool>) -> bool {
    let key_down = |vk: i32| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0;
    if inputs.keyboard.state == SLOT_BOUND && vk_for_key(inputs.keyboard.input).is_some_and(key_down) {
        return true;
    }
    if inputs.mouse.state == SLOT_BOUND && vk_for_mouse(inputs.mouse.input).is_some_and(key_down) {
        return true;
    }
    if inputs.controller.state == SLOT_BOUND {
        if let Some(pad) = pad {
            if controller_down(inputs.controller.input, pad) && chord_latched.unwrap_or(true) {
                return true;
            }
        }
    }
    false
}

// ---------------------------------------------------------------- per-frame (game thread)
struct FrameState {
    pulse_left: [u32; 2],
    held_applied: [bool; 2],
    /// Frames left on a queued press (0 = none) and the animation it was queued in.
    queued: [u32; 2],
    queued_anim: [i32; 2],
    /// B88 pad chord: chord button went down while the modifier was held (kept until the button is released).
    chord_latch: [bool; 2],
}

static FRAME_STATE: Mutex<FrameState> =
    Mutex::new(FrameState { pulse_left: [0; 2], held_applied: [false; 2], queued: [0; 2], queued_anim: [0; 2], chord_latch: [false; 2] });

/// B93h: any Nightfarer role marker (880000 + 100 * i) on the player.
pub(crate) fn is_nightfarer(player: &eldenring::cs::PlayerIns) -> bool {
    player.chr_ins.special_effect.entries().any(|e| (0..10).any(|i| e.param_id == ROLE_MARKER_BASE + i * 100))
}

/// Current TimeAct animation and its play time. Entry +0x8 is this frame's time (`play_time2`, private in
/// fromsoftware-rs; +0x4 is the previous frame's), the time base of the TAE events (ER 0x4310b0 -> 0x42dc90).
pub(crate) fn current_anim(player: &eldenring::cs::PlayerIns) -> (i32, f32) {
    let ta = player.chr_ins.modules.time_act.as_ref();
    let n = ta.anim_queue.len();
    if n == 0 {
        return (-1, 0.0);
    }
    let e = &ta.anim_queue[ta.read_idx as usize % n];
    let t = unsafe { *((e as *const eldenring::cs::CSChrTimeActModuleAnim as *const u8).add(8) as *const f32) };
    (e.anim_id, t)
}

/// Scholar photo stance (NR 603080, applied by the photo animations' TAE).
const SP_SCHOLAR_PHOTO_STANCE: i32 = 603080;

/// What the skill / ultimate request window allows now.
#[derive(Clone, Copy, Debug)]
struct PressWindow {
    anim: i32,
    t: f32,
    stay: bool,
    /// `Some` while a ported hero animation plays (its NR window table decides).
    hero: Option<(bool, bool)>,
    cancel_type: u32,
    input: bool,
    cancel: bool,
}

/// NR sets SKILL/ULTRA together with L2 on JT 106 (input) / JT 104 (cancel). In ER those JTs set only the L2 bits,
/// and only while the weapon-art cancel type (ActionFlag +0x10 bits 3..10, HKS SetArtCancelType) is 1 or 2; GA
/// writes 0 without a weapon art, then the next-attack (R1) windows stand in.
fn press_window(player: &eldenring::cs::PlayerIns) -> PressWindow {
    let flags = player.chr_ins.modules.action_flag.animation_action_flags;
    let (anim, t) = current_anim(player);
    let stay = flags.stay_state();
    let cancel_type = (flags.0 >> 3) & 0xFF;
    let hero = crate::nr_skill_windows::nr_skill_window(anim, t);
    // B81 (user test 2026-11-27: Scholar could not end the photo stance while moving): the photo animations keep their
    // JT 106 open, but while moving the TimeAct entry read here is the lower-body walk, which has none. NR merges the
    // windows of every playing animation; the photo stance marker 603080 (TAE 581000-581020) stands for that here.
    let photo = player.chr_ins.special_effect.entries().any(|e| e.param_id == SP_SCHOLAR_PHOTO_STANCE);
    let (input, cancel) = if stay || photo {
        (true, true)
    } else if let Some(w) = hero {
        w
    } else if let Some(w) = crate::nr_skill_windows::nr_common_skill_window(anim, t) {
        // NR added JT 106/104 to ER's jump / fall animations; GA's copies lack them (B49b: every press in a jump was
        // dropped).
        w
    } else if let Some(w) = crate::nr_weapon_windows::nr_weapon_skill_window(anim, t) {
        // build.md B80 (user 2026-11-26: NR's original window): NR opens SKILL/ULTRA on the animation's own JT 106 /
        // JT 104 whatever weapon is held; GA's cancel type 0 (no weapon art) keeps those JTs shut in ER, so the spans
        // come from the generated table of GA's TAEs.
        w
    } else {
        // No JT 106/104 in this animation: NR accepts no skill/ultimate press here (stay states are handled above).
        let _ = cancel_type;
        (false, false)
    };
    PressWindow { anim, t, stay, hero, cancel_type, input, cancel }
}

static PRESS_DIAG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn log_press_gate(kind: usize, what: &str, w: &PressWindow) {
    if PRESS_DIAG.fetch_add(1, Ordering::Relaxed) >= 120 {
        return;
    }
    crate::log_line(format!(
        "[nightfarer] {} {what}: anim {} t {:.3}, stay {}, hero window {:?}, cancel type {}, input {}, cancel {}",
        if kind == 0 { "skill" } else { "ultimate" },
        w.anim,
        w.t,
        w.stay,
        w.hero,
        w.cancel_type,
        w.input,
        w.cancel
    ));
}

/// Run before behavior/HKS each frame: mirror button state into player SpEffects.
pub fn update_player(player: &mut eldenring::cs::PlayerIns) {
    use eldenring::cs::ChrInsExt;
    FRAME.fetch_add(1, Ordering::Relaxed);
    let is_nightfarer = player
        .chr_ins
        .special_effect
        .entries()
        .any(|e| (0..10).any(|i| e.param_id == ROLE_MARKER_BASE + i * 100));
    let focus = game_has_focus();
    let bindings = BINDINGS.lock().map(|b| *b).unwrap_or_default();
    // XInputGetState on an empty slot is slow (Microsoft: poll empty slots only every few seconds):
    // read the pad only for a nightfarer with a controller binding, and back off while none is connected.
    // B88: the pad is also read for any nightfarer so HUD button prompts follow the device in use (input_device.rs).
    let wants_pad = is_nightfarer && focus && bindings.iter().any(|b| b.controller.state == SLOT_BOUND);
    let pad_any = if is_nightfarer && focus { xinput_get_state() } else { None };
    if let Some(p) = &pad_any {
        let g = &p.gamepad;
        crate::input_device::note_pad(g.buttons, g.left_trigger, g.right_trigger, g.thumbs);
    }
    if is_nightfarer && focus {
        crate::input_device::note_keyboard_mouse();
    }
    // B88 pad chord: the modifier's controller slot turns the skill/ultimate pad slots into "hold modifier + press"
    let chord = bindings[MODIFIER].controller.state == SLOT_BOUND;
    let chord_buttons = [0, 1].map(|k| {
        if chord && bindings[k].controller.state == SLOT_BOUND { bindings[k].controller.input } else { 0 }
    });
    CHORD_MODIFIER.store(bindings[MODIFIER].controller.input, Ordering::Relaxed);
    for k in 0..2 {
        CHORD_BUTTONS[k].store(chord_buttons[k], Ordering::Relaxed);
    }
    CHORD_ENABLED.store(chord && is_nightfarer, Ordering::Release);
    if chord && is_nightfarer {
        install_xinput_hook();
    }
    let pad_any = if chord && is_nightfarer && focus && pad_any.is_none() { xinput_get_state() } else { pad_any };
    let pad = if wants_pad { pad_any } else { None };
    let Ok(mut st) = FRAME_STATE.lock() else { return };
    for k in 0..2 {
        let down = pad.as_ref().is_some_and(|p| chord_buttons[k] != 0 && controller_down(chord_buttons[k], p));
        if !down {
            st.chord_latch[k] = false;
        } else if !st.chord_latch[k]
            && pad.as_ref().is_some_and(|p| controller_down(bindings[MODIFIER].controller.input, p))
        {
            st.chord_latch[k] = true;
            if focus && is_nightfarer {
                PRESSED_DEVICES[k].fetch_or(DEVICE_CONTROLLER, Ordering::AcqRel);
                PRESSED[k].store(true, Ordering::Release);
            }
        }
    }
    let duchess = is_nightfarer && player.chr_ins.special_effect.entries().any(|e| e.param_id == DUCHESS_ROLE);
    let undertaker = is_nightfarer && player.chr_ins.special_effect.entries().any(|e| e.param_id == UNDERTAKER_ROLE);
    let executor_beast = is_nightfarer
        && player.chr_ins.special_effect.entries().any(|e| e.param_id == EXECUTOR_ROLE)
        && (current_anim(player).0 % 1_000_000 == EXECUTOR_BEAST_HOLD_ANIM
            || player.chr_ins.special_effect.entries().any(|e| e.param_id == EXECUTOR_BEAST_SP));
    let window = if is_nightfarer { Some(press_window(player)) } else { None };
    for kind in 0..2 {
        let (press_sp, hold_sp) = SP_INPUT[kind];
        let pressed = PRESSED[kind].swap(false, Ordering::AcqRel);
        if kind == 0 && pressed && focus && is_nightfarer {
            SKILL_PRESS_EDGES.fetch_add(1, Ordering::Relaxed);
        }
        // Rows 884001/884002/884011/884012 have effectEndurance -1; re-apply while active so a
        // native clear (death, load) cannot desync, and remove explicitly on the falling edge.
        if let Some(w) = window.as_ref() {
            if pressed && focus {
                if (kind == 0 && duchess) || (kind == 1 && executor_beast) || (w.input && w.cancel) {
                    st.pulse_left[kind] = PRESS_PULSE_FRAMES;
                    st.queued[kind] = 0;
                    log_press_gate(kind, "press -> request", w);
                } else if w.input {
                    st.queued[kind] = PRESS_QUEUE_FRAMES;
                    st.queued_anim[kind] = w.anim;
                    log_press_gate(kind, "press -> queued", w);
                } else {
                    log_press_gate(kind, "press dropped (no input window)", w);
                }
            } else if st.queued[kind] > 0 {
                // NR ResetRequest runs when another action starts: a queued press survives hero -> hero transitions
                // (e.g. Raider 541000 -> 541001 -> 541002) but not a switch to an ordinary action.
                let switched = w.anim != st.queued_anim[kind] && w.hero.is_none() && !w.stay;
                if switched {
                    st.queued[kind] = 0;
                    log_press_gate(kind, "queued press reset (action changed)", w);
                } else if w.cancel {
                    st.pulse_left[kind] = PRESS_PULSE_FRAMES;
                    st.queued[kind] = 0;
                    log_press_gate(kind, "queued press -> request", w);
                } else {
                    st.queued_anim[kind] = w.anim;
                    st.queued[kind] -= 1;
                }
            }
        } else {
            st.queued[kind] = 0;
        }
        if st.pulse_left[kind] > 0 {
            // build.md B72: apply only when absent (the HKS core can consume it)
            if !crate::chr_has_speffect(&player.chr_ins, press_sp) {
                player.chr_ins.apply_speffect(press_sp, true);
            }
            st.pulse_left[kind] -= 1;
            if st.pulse_left[kind] == 0 {
                player.chr_ins.remove_speffect(press_sp);
            }
        }
        let down = is_nightfarer
            && focus
            && held(&bindings[kind], pad.as_ref(), chord.then_some(st.chord_latch[kind]))
            && !(kind == 1 && ULTIMATE_HOLD_BLOCKED.load(Ordering::Relaxed));
        if kind == 0 && undertaker && down != st.held_applied[kind] && HOLD_DIAG.fetch_add(1, Ordering::Relaxed) < 400 {
            crate::log_line(format!(
                "[nightfarer] undertaker skill {} at frame {} (press edges {}, pad {})",
                if down { "held" } else { "released" },
                FRAME.load(Ordering::Relaxed),
                SKILL_PRESS_EDGES.load(Ordering::Relaxed),
                if pad.is_some() { "read" } else { "not read" }
            ));
        }
        if down {
            if !crate::chr_has_speffect(&player.chr_ins, hold_sp) {
                player.chr_ins.apply_speffect(hold_sp, true);
            }
        } else if st.held_applied[kind] {
            player.chr_ins.remove_speffect(hold_sp);
        }
        st.held_applied[kind] = down;
    }
}

#[cfg(test)]
mod nr_skill_window_tests {
    use crate::nr_skill_windows::nr_skill_window;

    #[test]
    fn hookshot_move_input_then_cancel() {
        assert_eq!(nr_skill_window(500010, 0.1), Some((true, false)));
        assert_eq!(nr_skill_window(500010, 0.31), Some((true, true)));
    }

    #[test]
    fn windowless_hero_anims_block_and_others_are_uncovered() {
        assert_eq!(nr_skill_window(539000, 1.0), Some((false, false)));
        assert_eq!(nr_skill_window(565000, 0.5), Some((false, false)));
        assert_eq!(nr_skill_window(30000, 1.0), None);
    }

    #[test]
    fn nr_jump_windows_match_any_section() {
        use crate::nr_skill_windows::nr_common_skill_window;
        assert_eq!(nr_common_skill_window(2202020, 0.1), Some((true, false)));
        assert_eq!(nr_common_skill_window(2202020, 0.5), Some((true, true)));
        assert_eq!(nr_common_skill_window(202010, 0.9), Some((false, true)));
        assert_eq!(nr_common_skill_window(2020110, 0.5), None);
    }

    #[test]
    fn ironeye_second_throw_window() {
        assert_eq!(nr_skill_window(520005, 0.2), Some((false, false)));
        assert_eq!(nr_skill_window(520005, 0.5), Some((true, false)));
        assert_eq!(nr_skill_window(520005, 0.85), Some((true, true)));
    }
}

#[cfg(test)]
mod chord_tests {
    use super::*;

    fn pad(buttons: u16, lt: u8, rt: u8) -> XInputState {
        XInputState { packet: 0, gamepad: XInputGamepad { buttons, left_trigger: lt, right_trigger: rt, thumbs: [0; 4] } }
    }

    #[test]
    fn b88_chord_hides_only_with_modifier_and_until_release() {
        let mut latch = [false; 2];
        // RT alone: the game keeps its heavy attack
        let mut p = pad(0, 0, 255);
        assert_eq!(chord_hide(&mut p, PAD_Y, [PAD_RT, PAD_LT], &mut latch), [false, false]);
        assert_eq!(p.gamepad.right_trigger, 255);
        // RT released, then Y held + RT: hidden
        let mut p = pad(0, 0, 0);
        chord_hide(&mut p, PAD_Y, [PAD_RT, PAD_LT], &mut latch);
        let mut p = pad(0x8000, 0, 255);
        assert_eq!(chord_hide(&mut p, PAD_Y, [PAD_RT, PAD_LT], &mut latch), [true, false]);
        assert_eq!((p.gamepad.right_trigger, p.gamepad.buttons), (0, 0x8000));
        // Y let go first: RT stays hidden until released
        let mut p = pad(0, 0, 255);
        assert_eq!(chord_hide(&mut p, PAD_Y, [PAD_RT, PAD_LT], &mut latch), [true, false]);
        let mut p = pad(0, 0, 0);
        assert_eq!(chord_hide(&mut p, PAD_Y, [PAD_RT, PAD_LT], &mut latch), [false, false]);
        // a face-button chord clears its bit only
        let mut latch = [false; 2];
        let mut p = pad(0x8000 | 0x0200, 0, 0);
        chord_hide(&mut p, PAD_Y, [10, 0], &mut latch);
        assert_eq!(p.gamepad.buttons, 0x8000);
    }
}
