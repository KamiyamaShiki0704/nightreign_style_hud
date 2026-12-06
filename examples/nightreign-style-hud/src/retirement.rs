//! Deferred lifetime retirement: detach first, observe native readers drain,
//! then destroy only from FrameEnd. Raw addresses remain owned by this queue.
use eldenring::cs::{ChrIns, FieldInsHandle, WorldChrMan};
use std::sync::Mutex;
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
};

pub(crate) const TASK_OFFSETS: [usize; 6] = [0x418, 0x448, 0x478, 0x4a8, 0x4d8, 0x508];
pub(crate) const VECTOR_OFFSETS: [usize; 3] = [0x1f1b0, 0x1f1d0, 0x1f200];

#[derive(Default)]
pub(crate) struct DrainGate {
    quiet_frames: u8,
}
impl DrainGate {
    fn observe(&mut self, references: Option<usize>, proxies_clear: bool) -> bool {
        if references != Some(0) || !proxies_clear {
            self.quiet_frames = 0;
            return false;
        }
        self.quiet_frames = self.quiet_frames.saturating_add(1);
        self.quiet_frames >= 2
    }
}

pub(crate) struct Retired {
    pub world: usize,
    pub player: usize,
    pub character: usize,
    pub owner: usize,
    pub destructor: usize,
    pub handle: FieldInsHandle,
    pub gate: DrainGate,
    pub last_observation: Option<(Option<usize>, bool)>,
}
static QUEUE: Mutex<Vec<Retired>> = Mutex::new(Vec::new());

pub(crate) fn pending() -> bool {
    QUEUE.lock().map_or(true, |q| !q.is_empty())
}
pub(crate) fn enqueue(value: Retired) {
    // Poisoning is not recoverable by freeing a potentially live engine object.
    if let Ok(mut queue) = QUEUE.lock() {
        queue.push(value);
    }
}

/// World transitions can invalidate resources even when this allocation was
/// detached. Leak quarantined storage rather than invoking a stale destructor.
pub(crate) fn quarantine_all(reason: &str) {
    if let Ok(mut queue) = QUEUE.lock() {
        if !queue.is_empty() {
            crate::log_line(format_args!(
                "summon retirement: phase=quarantined count={} reason={reason}; allocations retained until process exit",
                queue.len()
            ));
            queue.clear();
        }
    }
}

pub(crate) fn player_address(world: &WorldChrMan) -> usize {
    world
        .main_player
        .as_ref()
        .map_or(0, |p| p.as_ref() as *const _ as usize)
}

/// Readability checks for one poll, with one `VirtualQuery` per memory region instead of one per word.
///
/// build.md B65: `NtQueryVirtualMemory` sizes the region it reports by walking that region's page tables, so on
/// ER's large heap regions every call is slow. The old check queried twice per post-physics chain node, once per
/// queued clone, which cost 30-65 ms per clone per frame end (hitches of 130-330 ms while 3-5 Restage clones
/// drained). A region is only trusted for the poll that queried it.
#[derive(Default)]
struct Probe {
    regions: [(usize, usize); 4],
    next: usize,
    queries: u32,
}

impl Probe {
    fn readable(&mut self, address: usize, size: usize) -> bool {
        if address == 0 {
            return false;
        }
        let Some(end) = address.checked_add(size) else {
            return false;
        };
        if self
            .regions
            .iter()
            .any(|&(base, limit)| address >= base && end <= limit)
        {
            return true;
        }
        self.queries += 1;
        let mut region = MEMORY_BASIC_INFORMATION::default();
        if (unsafe {
            VirtualQuery(
                Some(address as *const _),
                &mut region,
                std::mem::size_of_val(&region),
            )
        }) == 0
            || region.State != MEM_COMMIT
            || region.Protect.0 & (PAGE_GUARD.0 | PAGE_NOACCESS.0) != 0
        {
            return false;
        }
        let base = region.BaseAddress as usize;
        let Some(limit) = base.checked_add(region.RegionSize) else {
            return false;
        };
        if end > limit {
            return false;
        }
        self.regions[self.next] = (base, limit);
        self.next = (self.next + 1) % self.regions.len();
        true
    }

    fn word(&mut self, address: usize) -> Option<usize> {
        self.readable(address, 8)
            .then(|| unsafe { (address as *const usize).read_unaligned() })
    }
}

/// Why a reference scan could not be trusted (the gate then restarts its quiet count).
type ScanFailure = (&'static str, &'static str);

/// Adds, for each of `pointers`, how often it appears in the DLVector whose header is at `header`.
fn count_vector(
    probe: &mut Probe,
    (header, stride, name): (usize, usize, &'static str),
    pointers: &[usize],
    counts: &mut [usize],
) -> Result<(), ScanFailure> {
    let (Some(first), Some(last), Some(end)) = (
        probe.word(header + 8),
        probe.word(header + 16),
        probe.word(header + 24),
    ) else {
        return Err((name, "header unreadable"));
    };
    let Some(bytes) = last.checked_sub(first) else {
        return Err((name, "reversed bounds"));
    };
    if last > end || bytes % stride != 0 || bytes / stride > 65536 {
        return Err((name, "bad bounds"));
    }
    if bytes == 0 {
        return Ok(());
    }
    if !probe.readable(first, bytes) {
        return Err((name, "buffer unreadable"));
    }
    for i in 0..bytes / stride {
        let entry = unsafe { ((first + i * stride) as *const usize).read_unaligned() };
        for (count, &pointer) in counts.iter_mut().zip(pointers) {
            *count += usize::from(entry == pointer);
        }
    }
    Ok(())
}

/// One pass over the engine's character vectors and post-physics chain for every queued character.
/// `release_list` is the offset of the release list's `begin` field (build.md B66: the engine releases every
/// character on it at a world reset, so a retired character must be off it too). Returns the per-pointer counts
/// and the number of chain nodes walked.
fn references(
    probe: &mut Probe,
    world: usize,
    release_list: Option<usize>,
    pointers: &[usize],
) -> (Result<Vec<usize>, ScanFailure>, usize) {
    let mut counts = vec![0; pointers.len()];
    let vectors = VECTOR_OFFSETS
        .into_iter()
        .zip([8, 16, 8])
        .zip(["by-index vector", "by-distance vector", "by-priority vector"])
        .map(|((offset, stride), name)| {
            (world + eldenring::cs::world_chr_man_field_offset(offset), stride, name)
        })
        .chain(release_list.map(|begin| (world + begin - 8, 8, "release list")));
    for vector in vectors {
        if let Err(failure) = count_vector(probe, vector, pointers, &mut counts) {
            return (Err(failure), 0);
        }
    }
    // WorldChrMan_PostPhysics also traverses this (character,next) chain.
    let Some(mut node) = probe.word(world + eldenring::cs::world_chr_man_field_offset(0x1e6a8))
    else {
        return (Err(("post-physics chain", "head unreadable")), 0);
    };
    let mut visited = 0;
    while node != 0 {
        if visited >= 65536 {
            return (Err(("post-physics chain", "longer than 65536")), visited);
        }
        let (Some(character), Some(next)) = (probe.word(node), probe.word(node + 8)) else {
            return (Err(("post-physics chain", "node unreadable")), visited);
        };
        for (count, &pointer) in counts.iter_mut().zip(pointers) {
            *count += usize::from(character == pointer);
        }
        node = next;
        visited += 1;
    }
    (Ok(counts), visited)
}

/// A frame-end scan at least this long is logged (it runs inside the game frame). B66: 2.0 logged 745 lines in one
/// session; a region query costs about 0.25 ms, so 2-3 ms (9-10 queries) is the normal drain cost.
const SLOW_SCAN_MS: f32 = 5.0;

/// Must only be called by the FrameEnd callback, after native frame work.
/// No shared engine list is edited; the engine rebuilds lists after detachment.
pub(crate) fn poll(world: &mut WorldChrMan) {
    let Ok(mut queue) = QUEUE.lock() else {
        return;
    };
    if queue.is_empty() {
        return;
    }
    let current_world = world as *mut _ as usize;
    let current_player = player_address(world);
    // Do not dereference an orphan after a world/player transition. Keep its
    // storage quarantined rather than risking a second free during teardown.
    queue.retain(|item| {
        let same = item.world == current_world
            && item.player == current_player
            && current_player != 0;
        if !same {
            crate::log_line(format_args!(
                "summon retirement: handle={} phase=quarantined reason=world-or-player-changed; allocation retained until process exit",
                item.handle
            ));
        }
        same
    });
    if queue.is_empty() {
        return;
    }
    let started = std::time::Instant::now();
    let mut probe = Probe::default();
    let pointers: Vec<usize> = queue.iter().map(|item| item.character).collect();
    let (scan, chain) = references(
        &mut probe,
        current_world,
        crate::chr_lifecycle::release_list_begin(),
        &pointers,
    );
    let mut ready = None;
    for (i, item) in queue.iter_mut().enumerate() {
        let refs = scan.as_ref().ok().map(|counts| counts[i]);
        let proxies_clear = TASK_OFFSETS
            .iter()
            .all(|offset| probe.word(item.character + offset + 0x10) == Some(0));
        let observation = (refs, proxies_clear);
        if item.last_observation != Some(observation) {
            let why = match &scan {
                Err((part, what)) => format!(" ({part}: {what})"),
                Ok(_) => String::new(),
            };
            crate::log_line(format_args!(
                "summon retirement: handle={} phase=draining references={refs:?}{why} task_proxies_clear={proxies_clear}",
                item.handle
            ));
            item.last_observation = Some(observation);
        }
        if item.gate.observe(refs, proxies_clear) && ready.is_none() {
            ready = Some(i);
        }
    }
    let scan_ms = started.elapsed().as_secs_f32() * 1000.0;
    if scan_ms >= SLOW_SCAN_MS {
        crate::log_line(format_args!(
            "summon retirement: slow scan {scan_ms:.1}ms for {} queued (region queries {}, chain {chain} nodes)",
            queue.len(),
            probe.queries
        ));
    }
    // build.md B64: at most one native destructor per FrameEnd; the others keep their quiet count and wait.
    let Some(i) = ready else {
        return;
    };
    let item = queue.swap_remove(i);
    crate::log_line(format_args!(
        "summon retirement: handle={} phase=before-destructor character={:#x} quiet_frame_ends=2",
        item.handle, item.character
    ));
    // The lookup and both vtables were verified before detaching ownership.
    let destructor: unsafe extern "C" fn(*mut ChrIns, u32) =
        unsafe { std::mem::transmute(item.destructor) };
    let owner = unsafe { &*(item.owner as *const eldenring::dlkr::DLAllocator) };
    let destroying = std::time::Instant::now();
    crate::chr_lifecycle::teardown_with_owner(
        |delete| unsafe { destructor(item.character as *mut ChrIns, delete as u32) },
        || (owner.vftable.deallocate)(owner, item.character as *const u8),
    );
    // The slot was detached earlier and may now be reused; NEVER clear it here.
    crate::log_line(format_args!(
        "summon removed: handle={} outcome=destroyed retirement=frame-end-drained destructor={:.1}ms scan={scan_ms:.2}ms region_queries={} chain={chain}",
        item.handle,
        destroying.elapsed().as_secs_f32() * 1000.0,
        probe.queries
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_reader_blocks_free_until_two_quiet_frame_ends() {
        let mut gate = DrainGate::default();
        assert!(!gate.observe(Some(1), true)); // exact failure pattern: old list owns pointer
        assert!(!gate.observe(Some(0), false)); // still registered task
        assert!(!gate.observe(Some(0), true));
        assert!(!gate.observe(None, true)); // failed observation resets progress
        assert!(!gate.observe(Some(0), true));
        assert!(gate.observe(Some(0), true));
    }
    #[test]
    fn b65_probe_queries_a_region_once_per_poll() {
        let data = vec![7usize; 4096];
        let base = data.as_ptr() as usize;
        let mut probe = Probe::default();
        assert!(!probe.readable(0, 8));
        assert_eq!(probe.queries, 0);
        for i in 0..data.len() {
            assert_eq!(probe.word(base + i * 8), Some(7));
        }
        assert_eq!(probe.queries, 1);
    }
    #[test]
    fn b65_one_pass_counts_every_queued_pointer() {
        let field = |legacy: usize| eldenring::cs::world_chr_man_field_offset(legacy) / 8;
        let mut world = vec![0usize; 0x1f300 / 8];
        let (a, b, c, d) = (0x1000usize, 0x2000usize, 0x3000usize, 0x4000usize);
        let by_index = vec![a, b, a];
        let by_distance = vec![b, 1, c, 2];
        let chain_tail = vec![c, 0];
        let chain_head = vec![a, chain_tail.as_ptr() as usize];
        for (legacy, buffer) in [(0x1f1b0, &by_index), (0x1f1d0, &by_distance)] {
            let first = buffer.as_ptr() as usize;
            world[field(legacy) + 1] = first;
            world[field(legacy) + 2] = first + buffer.len() * 8;
            world[field(legacy) + 3] = first + buffer.len() * 8;
        }
        world[field(0x1e6a8)] = chain_head.as_ptr() as usize;
        let mut probe = Probe::default();
        let (scan, chain) = references(&mut probe, world.as_ptr() as usize, None, &[a, b, c, d]);
        assert_eq!(scan, Ok(vec![3, 2, 2, 0]));
        assert_eq!(chain, 2);
        // build.md B66: a character still on the release list is not drained.
        let release = vec![d, a];
        let begin = 0x1e640;
        world[begin / 8] = release.as_ptr() as usize;
        world[begin / 8 + 1] = release.as_ptr() as usize + 16;
        world[begin / 8 + 2] = release.as_ptr() as usize + 16;
        let (scan, _) = references(&mut probe, world.as_ptr() as usize, Some(begin), &[a, b, c, d]);
        assert_eq!(scan, Ok(vec![4, 2, 2, 1]));
        world[field(0x1f1d0) + 2] = world[field(0x1f1d0) + 1] + 8; // half an entry
        let (scan, _) = references(&mut probe, world.as_ptr() as usize, None, &[a]);
        assert_eq!(scan, Err(("by-distance vector", "bad bounds")));
    }
    #[test]
    fn bound_world_vectors_match_native_consumers() {
        assert_eq!(
            std::mem::offset_of!(WorldChrMan, chr_inses_by_distance),
            0x1f1d0
        );
        assert_eq!(
            std::mem::offset_of!(WorldChrMan, chr_inses_by_update_priority),
            0x1f200
        );
        assert_eq!(
            std::mem::size_of::<eldenring::cs::ChrInsDistanceEntry>(),
            16
        );
    }
}
