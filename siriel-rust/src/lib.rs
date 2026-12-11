//! siriel-rust **library** target — the `no_std` engine core as a crate
//! dependency.
//!
//! The crate used to be bin-only. The embedded app (`../siriel-embedded`)
//! consumes the Tier 1 engine core through this lib:
//!
//! ```toml
//! [dependencies]
//! siriel-rust = { path = "../siriel-rust", default-features = false, features = ["no_std"] }
//! ```
//!
//! With `feature = "no_std"` the lib turns `#![no_std]`, pulls in `alloc`, and
//! exposes the Tier 1 engine subset under [`modules`] — the *same* source tree
//! the `no_std_proof` bin type-checks (`src/no_std/modules.rs`, pulled in via
//! `#[path]`). The module root is named `modules` so the sources' internal
//! `crate::modules::…` cross-references (`engine_globals` → `engine_cc`,
//! `load235` → `sound`) resolve unchanged.
//!
//! Without the feature (desktop raylib / macroquad / headless drivers, wasm)
//! the lib is intentionally EMPTY: the drivers compile the engine through
//! their own bin-side module tree, so nothing here can perturb the parity
//! builds (`verify_parity.sh` stays 0/0).
//!
//! What is here: the Tier 1 core (flat globals, FLI decoder, C-API boundary,
//! quit/select-level menus, level/config loader), the gifdat image decoder,
//! AND the real `engine_cc` run loop + `menu` + the game menus — the same
//! code the desktop engine runs, with no_std seams (datx_no_std,
//! sound_no_std, menu_sync_shim) standing in for the IO backends. Only the
//! sound backend itself (I2S) is still pending. The big flat globals are
//! PSRAM-placable on ESP32-S31 via the `.siriel.bss` link section (see
//! `siriel-embedded/siriel-psram.x`).

#![cfg_attr(feature = "no_std", no_std)]
#![cfg_attr(
    not(feature = "no_std"),
    allow(dead_code, unused_imports, unused_variables)
)]

#[cfg(feature = "no_std")]
extern crate alloc;

// Bare-metal debug-logging seam: the engine's DBG_* / harness hooks log via
// eprintln!/println! on desktop.  Under no_std there is no std io, so the
// macros are inert no-ops (args dropped).  Defined at the crate root BEFORE
// `pub mod modules` so every module pulled in via #[path] sees them.
#[cfg(feature = "no_std")]
macro_rules! eprintln {
    ($($arg:tt)*) => {};
}
// Kept for symmetry with the eprintln! seam above: any module that logs via
// println! compiles unchanged under no_std.  Currently unused, hence the
// allow.
#[cfg(feature = "no_std")]
#[allow(unused_macros)]
macro_rules! println {
    ($($arg:tt)*) => {};
}

/// The shared engine module tree, compiled under `#![no_std]`.
///
/// Only present with `feature = "no_std"`; on desktop builds this module does
/// not exist (the lib is empty) so the drivers are unaffected.
#[cfg(feature = "no_std")]
#[path = "no_std/modules.rs"]
pub mod modules;
