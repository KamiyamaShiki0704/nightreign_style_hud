// Transplantation feat-nr-nightfarers-to-er build.md B71 (user 2026-11-24: "fps drops to 40 in combat").
// CPU time of this DLL inside the game: ilhook callbacks, vftable wrappers and the FD4 tasks, per 10 s window, reported
// with the "[perf] game" line. Only the pre-behavior task and the HUD render were timed before. Off unless
// nightfarer_debug.ini says perf=1 (two Instant reads per call otherwise cost on the hottest hooks).

const HOOK_PERF_SLOTS: usize = 48;

static HOOK_PERF_ON: LazyLock<bool> = LazyLock::new(|| revenant_cleanup::debug_flag("perf"));
static HOOK_PERF_NAMES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
static HOOK_PERF_CALLS: [AtomicU64; HOOK_PERF_SLOTS] = [const { AtomicU64::new(0) }; HOOK_PERF_SLOTS];
static HOOK_PERF_NS: [AtomicU64; HOOK_PERF_SLOTS] = [const { AtomicU64::new(0) }; HOOK_PERF_SLOTS];
static HOOK_PERF_MAX_NS: [AtomicU64; HOOK_PERF_SLOTS] = [const { AtomicU64::new(0) }; HOOK_PERF_SLOTS];

/// Slot of a named site (registered once; the last slot collects overflow).
fn hook_perf_slot(name: &'static str) -> usize {
    let Ok(mut names) = HOOK_PERF_NAMES.lock() else { return HOOK_PERF_SLOTS - 1 };
    if let Some(i) = names.iter().position(|n| *n == name) {
        return i;
    }
    if names.len() >= HOOK_PERF_SLOTS - 1 {
        return HOOK_PERF_SLOTS - 1;
    }
    names.push(name);
    names.len() - 1
}

struct HookPerf(usize, Option<Instant>);

impl HookPerf {
    fn new(slot: usize) -> Self {
        Self(slot, HOOK_PERF_ON.then(Instant::now))
    }
}

impl Drop for HookPerf {
    fn drop(&mut self) {
        if let Some(start) = self.1 {
            let ns = start.elapsed().as_nanos() as u64;
            HOOK_PERF_CALLS[self.0].fetch_add(1, Ordering::Relaxed);
            HOOK_PERF_NS[self.0].fetch_add(ns, Ordering::Relaxed);
            HOOK_PERF_MAX_NS[self.0].fetch_max(ns, Ordering::Relaxed);
        }
    }
}

/// `hook_perf!("name");` times the rest of the enclosing block.
macro_rules! hook_perf {
    ($name:literal) => {
        let _hook_perf = {
            static SLOT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
            HookPerf::new(*SLOT.get_or_init(|| hook_perf_slot($name)))
        };
    };
}

/// One line for the 10 s perf summary: total DLL time per game frame and the heaviest sites (then reset).
fn hook_perf_summary(frames: u64) -> Option<String> {
    if !*HOOK_PERF_ON {
        return None;
    }
    let names = HOOK_PERF_NAMES.lock().ok()?.clone();
    let mut rows: Vec<(&str, u64, u64, u64)> = (0..HOOK_PERF_SLOTS)
        .map(|i| {
            (
                names.get(i).copied().unwrap_or("other"),
                HOOK_PERF_CALLS[i].swap(0, Ordering::Relaxed),
                HOOK_PERF_NS[i].swap(0, Ordering::Relaxed),
                HOOK_PERF_MAX_NS[i].swap(0, Ordering::Relaxed),
            )
        })
        .filter(|r| r.1 > 0)
        .collect();
    rows.sort_by(|a, b| b.2.cmp(&a.2));
    let frames = frames.max(1);
    let total: u64 = rows.iter().map(|r| r.2).sum();
    let top: Vec<String> = rows
        .iter()
        .take(10)
        .map(|(name, calls, ns, max)| {
            format!(
                "{name} {:.0} us/frame ({} calls/frame, max {} us)",
                *ns as f64 / frames as f64 / 1000.0,
                calls / frames,
                max / 1000
            )
        })
        .collect();
    Some(format!(
        "[perf] dll game-side {:.2} ms/frame: {}",
        total as f64 / frames as f64 / 1_000_000.0,
        top.join("; ")
    ))
}

// build.md B73: game-frame phases. The DLL's FD4 tasks sit in 12 task groups of every game frame; the time between two
// consecutive task entries is the engine's own work between those groups (behavior/HKS, physics, damage, draw, ...),
// so a phase that grows in combat or as a Nightfarer shows where the frame time goes (perf=1).
const PHASE_NAMES: [&str; 12] = [
    "pre-behavior", "pre-cloth", "draw-param", "sound", "post-physics", "post-physics(2)", "dmg-pre", "dmg-post",
    "menu", "scaleform", "draw-pre", "frame-end",
];
static PHASE_LAST: Mutex<Option<(usize, Instant)>> = Mutex::new(None);
static PHASE_NS: [[AtomicU64; 12]; 12] = [const { [const { AtomicU64::new(0) }; 12] }; 12];

fn phase_mark(id: usize) {
    if !*HOOK_PERF_ON || id >= PHASE_NAMES.len() {
        return;
    }
    let now = Instant::now();
    let Ok(mut last) = PHASE_LAST.lock() else { return };
    if let Some((prev, t)) = *last {
        PHASE_NS[prev][id].fetch_add(now.saturating_duration_since(t).as_nanos() as u64, Ordering::Relaxed);
    }
    *last = Some((id, now));
}

/// The longest phase transitions per game frame in this window (then reset).
fn phase_summary(frames: u64) -> Option<String> {
    if !*HOOK_PERF_ON {
        return None;
    }
    let frames = frames.max(1) as f64;
    let mut rows = Vec::new();
    for (a, row) in PHASE_NS.iter().enumerate() {
        for (b, cell) in row.iter().enumerate() {
            let ns = cell.swap(0, Ordering::Relaxed);
            if ns > 0 {
                rows.push((ns as f64 / frames / 1_000_000.0, PHASE_NAMES[a], PHASE_NAMES[b]));
            }
        }
    }
    rows.sort_by(|x, y| y.0.total_cmp(&x.0));
    let total: f64 = rows.iter().map(|r| r.0).sum();
    let top: Vec<String> = rows.iter().take(8).map(|(ms, a, b)| format!("{a}->{b} {ms:.2}")).collect();
    Some(format!("[perf] frame phases {total:.2} ms/frame: {}", top.join("; ")))
}
