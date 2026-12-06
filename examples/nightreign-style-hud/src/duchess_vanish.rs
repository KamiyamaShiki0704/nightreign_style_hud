// Duchess Finale: enemies lose their target (Transplantation feat-nr-nightfarers-to-er, B45; static RE:
// Saved/mod-probe/feat-nr-nightfarers-to-er/20261119-duchess-vanish-re).
//
// NR's targeting drops any target that carries stateInfo 600 ("concealment"). ER has the same kind of rule, but
// it needs both sides: the AI must carry stateInfo 331 and the target 332 (slot forget 0x3398c0, perception filter
// 0x338100). The ported concealment SpEffect 703500 now carries 332 (closure rowSet), and these two 2-byte patches
// drop the "AI itself has 331" condition, so a 332 target alone is forgotten / not perceived, like NR's 600.
// In GA only 703500 carries 332 (user's Gael AI rows carry 331 and keep working: their 331 path is unchanged).
//   P1 0x339962 `je +0x1a` -> nop nop (slot forget: skip the 331 test on the AI)
//   P2 0x338127 `je +0x08` -> nop nop (perception filter: [rbx+0xA0] = emitter has 332 -> not perceived)
//   P4 0x339909 `je +0x73` -> nop nop (clear block also for records from sight / hits / team sharing)

const DUCHESS_VANISH_PATCHES: [(usize, usize, &[u8]); 3] = [
    (
        0x339953,
        0x339962,
        &[
            0xba, 0x4b, 0x01, 0x00, 0x00, 0x49, 0x8b, 0xcf, 0xe8, 0x60, 0xb8, 0x00, 0x00, 0x84, 0xc0, 0x74, 0x1a, 0x48, 0x8b, 0x07,
            0xba, 0x4c, 0x01, 0x00, 0x00, 0x48, 0x8b, 0xcf, 0xff, 0x50, 0x38, 0x84, 0xc0, 0x74, 0x08,
        ],
    ),
    (
        0x33811b,
        0x338127,
        &[
            0xba, 0x4b, 0x01, 0x00, 0x00, 0xe8, 0x2b, 0x23, 0x1c, 0x00, 0x84, 0xc0, 0x74, 0x08, 0x32, 0xc0, 0x48, 0x83, 0xc4, 0x20,
            0x5b, 0xc3,
        ],
    ),
    // P4 (B46): the clear block in 0x3398c0 runs only for records flagged +0x3B (registered by proximity only);
    // records from sight, hits and team sharing kept her targeted in combat. NR's 600 check is not gated.
    (
        0x3398e3,
        0x339909,
        &[
            0x80, 0x79, 0x3b, 0x00, 0x4d, 0x8b, 0xf8, 0x49, 0x89, 0x73, 0x10, 0x48, 0x8b, 0xd9, 0x4d, 0x89, 0x6b, 0xd0, 0x4d, 0x8b,
            0xe9, 0x4d, 0x89, 0x73, 0xc8, 0x41, 0x0f, 0x29, 0x73, 0xb8, 0x41, 0x0f, 0x29, 0x7b, 0xa8, 0x0f, 0x28, 0xf9, 0x74, 0x73,
        ],
    ),
];

fn install_duchess_vanish(image: usize) {
    use windows::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, VirtualProtect};
    for (check, patch, expected) in DUCHESS_VANISH_PATCHES {
        let live = unsafe { std::slice::from_raw_parts((image + check) as *const u8, expected.len()) };
        let at = patch - check;
        if live[at..at + 2] == [0x90, 0x90] {
            continue; // already patched
        }
        if live != expected {
            log_line(format!("[nightfarer] Duchess vanish patch at 0x{patch:x} skipped: code bytes differ"));
            continue;
        }
        let target = (image + patch) as *mut u8;
        let mut old = PAGE_PROTECTION_FLAGS(0);
        if unsafe { VirtualProtect(target as *const std::ffi::c_void, 2, PAGE_EXECUTE_READWRITE, &mut old) }.is_err() {
            log_line(format!("[nightfarer] Duchess vanish patch at 0x{patch:x}: VirtualProtect failed"));
            continue;
        }
        unsafe { std::ptr::write_unaligned(target as *mut u16, 0x9090) };
        let mut restored = PAGE_PROTECTION_FLAGS(0);
        let _ = unsafe { VirtualProtect(target as *const std::ffi::c_void, 2, old, &mut restored) };
        log_line(format!("[nightfarer] Duchess vanish patch at 0x{patch:x} applied (stateInfo 332 target alone is forgotten)"));
    }
}
