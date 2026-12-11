//! no_std_proof.rs — Phase 1 `no_std` compile proof.
//!
//! Compiles the Tier 1 engine core — the flat globals (`engine_globals`), the
//! FLI decoder (`flic`), the clean C-API boundary (`siriel_core`), the quit /
//! select-level menus, and the level/config loader (`load235`) — under
//! `#![no_std]` for a bare-metal target. `thumbv7em-none-eabihf` is used here
//! as a Cortex-M4F stand-in; the real ESP32-S3 (Xtensa LX7) target needs the
//! Xe-LLVM / esp-hal toolchain and lands in Phase 6 — the *source* proof is
//! target-independent, so any `*-none-*` triple validates the same code.
//!
//! This is a COMPILE proof (`cargo check`), not a running game:
//!   * `extern "C"` symbols owned by later-phase modules (datx IO, sound
//!     output, the engine run-loop, the allocator) are *declared* but not
//!     *defined* here, so this bin is type-checked, never linked. Linking, a
//!     `GlobalAlloc` (esp-alloc) and the DAT/flash backend are Phase 2+.
//!   * The `engine_cc` / `sound` cross-references the Tier 1 core needs
//!     (`FlicPlayer` + geometry consts; `TConfig`) are provided as verbatim
//!     replicas in `src/no_std/modules.rs`.
//!
//! Check it with:
//!   cargo check --bin no_std_proof --target thumbv7em-none-eabihf \
//!       --no-default-features --features no_std
#![no_std]
#![no_main]

extern crate alloc;

use core::panic::PanicInfo;

/// Bare-metal panic handler. No console / semihosting yet (Phase 5/6 wires a
/// real halting handler); spin so a trap stays observable on-target.
#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {}
}

/// Placeholder global allocator for the Phase 1 compile proof. The proof is
/// `cargo check`ed (never run), so this only satisfies the `#[global_allocator]`
/// requirement every `no_std` crate that touches the allocator must meet — it
/// returns null for every request. Phase 4 swaps in `esp-alloc` (a PSRAM-backed
/// heap) for the real on-target build.
struct NullAlloc;

unsafe impl core::alloc::GlobalAlloc for NullAlloc {
    unsafe fn alloc(&self, _layout: core::alloc::Layout) -> *mut u8 {
        core::ptr::null_mut()
    }
    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: core::alloc::Layout) {}
}

#[global_allocator]
static ALLOC: NullAlloc = NullAlloc;

/// The Tier 1 engine subset lives in the crate's **lib** target
/// (`siriel_rust::modules`, see `src/lib.rs` + `src/no_std/modules.rs`) —
/// the exact same tree the embedded app (`../siriel-embedded`) consumes as a
/// path dependency. Referencing it here makes `cargo check --bin
/// no_std_proof` type-check the lib for the bare-metal target, i.e. the proof
/// validates the shipped crate surface, not a private copy. The modules'
/// internal `crate::modules::…` cross-references (`engine_globals` →
/// `engine_cc`, `load235` → `sound`) resolve inside the lib unchanged.
#[allow(unused_imports)]
use siriel_rust::modules as _engine_modules;
