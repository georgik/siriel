//! sound_no_std — the SILENT sound seam for the bare-metal build.
//!
//! engine_cc.rs (the main game logic) and the game-menu modules extern the
//! sound helpers that sound.rs provides on desktop (pust/pust2/soundplaying/
//! sound_enabled/reload_sound/pust_extra/Initsbx/LoadSounds).  The Korvo-1
//! has no audio backend yet, so every helper here is a no-op: the engine runs
//! identically minus sound. An I2S/DAC backend is a later phase — sound.rs
//! stays std-only until then.
//!
//! Signatures mirror the extern declarations in engine_cc.rs exactly.
//! KEEP-IN-SYNC with sound.rs's public API.

use core::ffi::{c_char, c_int};

/// Play sound block `snd` (fire-and-forget).  Silent no-op.
#[no_mangle]
pub unsafe extern "C" fn pust(_snd: c_int) {}

/// Play sound block `n` + flush the pending key (strata_zivota path).
#[no_mangle]
pub unsafe extern "C" fn pust2(_n: c_int) {}

/// Is sound block `num` currently playing?  Silent: never playing.
#[no_mangle]
pub unsafe extern "C" fn soundplaying(_num: c_int) -> c_int {
    0
}

/// Is sound enabled at all?  Silent: disabled.
#[no_mangle]
pub unsafe extern "C" fn sound_enabled() -> c_int {
    0
}

/// (Re)load sound `num` from DAT `dat`, head name `meno`.  Silent no-op.
#[no_mangle]
pub unsafe extern "C" fn reload_sound(_num: c_int, _dat: *const c_char, _meno: *const c_char) {}

/// Extra effect trigger (funk=19 MRAZAK/GOD/MIX object sound).  Silent no-op.
#[no_mangle]
pub unsafe extern "C" fn pust_extra(_n: c_int) {}

/// Open the audio device early (engine_init_core calls it).  Silent no-op.
#[no_mangle]
pub unsafe extern "C" fn Initsbx() {}

/// Load the sound blocks (engine init).  Silent no-op.
#[no_mangle]
pub unsafe extern "C" fn LoadSounds() {}
