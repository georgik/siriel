//! siriel_core — port of `siriel-c/src/c/siriel_core.c` (the clean C-API
//! boundary over the engine).
//!
//! This is the *front face* the Rust driver drives. `src/ffi.rs` declares the
//! clean `siriel_*` symbols; the driver calls `siriel_init / step / shutdown /
//! set_clock / press_key / framebuffer / state / generation`. The C
//! `siriel_core.c` was a thin 73-line layer that forwarded each clean call to
//! the engine's **FPC-mangled** entry point (`P$SIRIEL3_$$_ENGINE_*`), because
//! that layer had to stay a drop-in for the old Pascal engine.
//!
//! Now the engine is 100% Rust (the `*_core` bodies live in `engine_cc.rs`),
//! so this port forwards each clean call to the matching `engine_*_core`
//! symbol directly — **no FPC-mangled name, no `__asm__` label, no C file**.
//! The `*_core` symbols are `#[no_mangle] extern "C"` in `engine_cc.rs`, so the
//! macOS `_` prefix is handled by the compiler exactly as it would be for C —
//! which is precisely why the old shim layer could never be moved to Rust via
//! `#[link_name]`.
//!
//! FAITHFULNESS CONTRACT
//!   * Behaviour-neutral: each `siriel_*` is a 1-line forward to an already
//!     byte-faithful `engine_*_core`. No logic changes, only the call site.
//!   * The ABI must match `siriel_core.h` exactly (the driver + any C caller
//!     bind to it via `ffi.rs`), so signatures are copied verbatim.
//!
//! WHY IT WAS LEFT IN C (and why it is now portable)
//!   * It is pure glue: it owns no state and calls only the `*_core` engines.
//!   * The only thing that ever forced it to stay C was the FPC-mangled
//!     forwarding — once the engine is Rust, the forwarding can call the clean
//!     `*_core` names directly, so there is no reason to keep a C copy.

// Only silence lints when siriel_core is still C (`rust_siriel_core` off) —
// keep them live in the full-RUST parity build.
#![cfg_attr(
    not(rust_siriel_core),
    allow(dead_code, unused_imports, unused_variables)
)]

use core::ffi::{c_int, c_ushort};

// The engine-control cores the clean API forwards to. Defined as extern "C"
// (NOT via the module path) so the symbol resolves whether the backing module
// is Rust (`engine_cc.rs`, #[no_mangle]) or still C (`engine_cc.c`) — i.e. in
// any module configuration, not just the full-RUST one. Mirrors how
// `engine_cc.rs` self-declares its own cross-module calls.
extern "C" {
    pub fn engine_init_core();
    pub fn engine_step_core();
    pub fn engine_shutdown_core();
    pub fn engine_press_key_core(kword: c_ushort);
    pub fn engine_set_clock_core(c: c_int);
    pub fn engine_buffer_core() -> *mut u8;
    pub fn engine_generation_core() -> c_int;
    pub fn engine_state_core() -> c_int;
}

#[cfg(rust_siriel_core)]
#[no_mangle]
pub unsafe extern "C" fn siriel_init() {
    unsafe {
        engine_init_core();
    }
}

#[cfg(rust_siriel_core)]
#[no_mangle]
pub unsafe extern "C" fn siriel_shutdown() {
    unsafe {
        engine_shutdown_core();
    }
}

#[cfg(rust_siriel_core)]
#[no_mangle]
pub unsafe extern "C" fn siriel_step() {
    unsafe {
        engine_step_core();
    }
}

#[cfg(rust_siriel_core)]
#[no_mangle]
pub unsafe extern "C" fn siriel_set_clock(clock: c_int) {
    unsafe {
        engine_set_clock_core(clock);
    }
}

#[cfg(rust_siriel_core)]
#[no_mangle]
pub unsafe extern "C" fn siriel_press_key(dos_key: u16) {
    unsafe {
        engine_press_key_core(dos_key as c_ushort);
    }
}

#[cfg(rust_siriel_core)]
#[no_mangle]
pub unsafe extern "C" fn siriel_framebuffer() -> *const u8 {
    unsafe { engine_buffer_core() as *const u8 }
}

#[cfg(rust_siriel_core)]
#[no_mangle]
pub unsafe extern "C" fn siriel_state() -> c_int {
    unsafe { engine_state_core() }
}

#[cfg(rust_siriel_core)]
#[no_mangle]
pub unsafe extern "C" fn siriel_generation() -> c_int {
    unsafe { engine_generation_core() }
}
