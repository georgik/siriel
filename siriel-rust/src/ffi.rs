// ffi.rs — the C ref-lib boundary.
//
// Two kinds of symbols live here:
//   1. CALL  — functions the Rust driver calls into the C engine
//              (the siriel_core clean API + a few probes).
//   2. GLOBAL — the flat game globals from siriel.h (accessed as `static mut`).
//
// Keeping these in one file means every module knows the exact ABI. When you
// port a module, you usually ADD to this list (a new symbol the module now
// reads/writes) rather than change it.

#![allow(non_upper_case_globals)]
// All the FFI bindings here (probe consts, extern decls, flat globals) are
// intentionally present but only *used* by some bins; the "never used"
// dead_code warning is expected for the test/probe surface, so allow it for
// this module only (dead_code stays a live warning in the ported modules).
#![allow(dead_code)]

use std::os::raw::c_int;

// ---- siriel_core clean API (siriel_core.c) — the driver drives these ----
extern "C" {
    pub fn siriel_init();
    pub fn siriel_shutdown();
    pub fn siriel_step();
    pub fn siriel_set_clock(clock: c_int);
    pub fn siriel_press_key(dos_key: u16);
    pub fn siriel_framebuffer() -> *const u8;
    pub fn siriel_state() -> c_int;
    pub fn siriel_generation() -> c_int;
}

// ---- probes the driver uses (defined in engine.c) ----
extern "C" {
    // non-zero once the DAT CONFIG has been parsed (state 0 done)
    pub fn cc_cfg_present() -> c_int;
    // TEST HOOKS: copy the whole 8-bit back buffer / ^te tile table out for
    // all-C vs full-RUST diffing (see the load235 render-gap probe).
    pub fn cc_dbg_video_buffer_dump(out: *mut u8);
    pub fn cc_dbg_g_te_dump(out: *mut u8);
    // st.mie grid / whole st (defined in load235, not engine.c) -- same
    // diffing purpose.
    pub fn cc_dbg_st_dump(out: *mut u8);
    // palx palette (defined in engine.c) -- frame_rgb = palx[video_buffer].
    pub fn cc_dbg_palx_dump(out: *mut u8);
    // Render-position globals (defined in engine.c) -- player/camera/level.
    pub fn cc_dbg_render_globals_dump(out: *mut u8);
    // g_vec object array (defined in load235, not engine.c) -- same
    // diffing purpose: a divergence here shifts the scene.
    pub fn cc_dbg_g_vec_dump(out: *mut u8);
    // maze discovery map (defined in engine.c) -- fog-of-war state.
    pub fn cc_dbg_maze_dump(out: *mut u8);
    // REVERT-TEST PROBE decls.
    pub fn cc_dbg_ar_dump(out: *mut u8);
    pub fn cc_dbg_g_frame_dump(out: *mut u8);
    #[allow(clippy::unused_unit)]
    pub fn cc_dbg_dump_vec();
    pub fn cc_pp_probe(xx: u16, steps: i32) -> i32;
    // object count for the loaded level (defined in load235) -- bounds the
    // pouzi_predmet probe loop.
    pub static mut g_nahrane_veci: u16;
    #[allow(clippy::unused_unit)]
    pub fn cc_dbg_dump_text();
    pub fn cc_dbg_pp_set_inf7(num: u16, inf7: u16);
    // TEST HOOKS (engine.c, always compiled): force a level win (cc_win_now ->
    // accomplished() -> acc_init -> state 22) and force the run-loop state
    // directly (cc_dbg_set_state, e.g. 20 = game-over / 22 = level-complete).
    pub fn cc_win_now();
    pub fn cc_dbg_set_state(s: c_int);
    // TEST HOOK: run the real "use object" effect (LOAD235.PAS use_vec) for the
    // pointed-at object index <mov> -- exercises the cc_use_vec slice.
    pub fn cc_use_vec(mov: u16);
    // TEST HOOK: reset the state-21 level-load guard so the next step reloads
    // g_old_level's block even if g_old_level did not change.
    pub fn cc_dbg_reload_level();
    // flat engine global: the current level index (state-21 load block reads it).
    pub static mut g_old_level: u8;
}

// ---- flat game globals (siriel.h) ----
// The driver mostly drives via the clean API (siriel_step/state/framebuffer)
// and does NOT touch the flat globals directly. A module that ports logic
// (e.g. sound reading g_cfg) will declare the specific globals it needs here,
// mirroring their layout in siriel.h.

// ---- constants mirrored from siriel_core.h ----
pub const FW: usize = 640;
pub const FH: usize = 480;
pub const FB_BYTES: usize = FW * FH * 3;

// DOS key words (scan << 8 | ascii). Arrows have no ASCII; ENTER/ESC/SPACE as
// documented alongside the siriel-c C sources.
pub const KEY_ENTER: u16 = 0x1c0d;
pub const KEY_DOWN: u16 = 0x5000;
pub const KEY_UP: u16 = 0x4800;
pub const KEY_ESC: u16 = 0x011b;

// TEST-PROBE sizes for the load235 render-gap oracle.  These mirror the C
// engine's static buffers (see cc_dbg_video_buffer_dump / cc_dbg_g_te_dump in
// engine.c).  Dumped per step when SIRIEL_VB_DUMP=<dir> is set, so the 8-bit
// back buffer (and the ^te tile table) can be diffed all-C vs full-RUST.
pub const VBUFSZ_PROBE: usize = FW * FH; /* 640*480 = 307200 */
pub const G_TE_SIZE_PROBE: usize = 190 * 256; /* NUM_TILES*256    */
pub const ST_SIZE_PROBE: usize = 1113; /* sizeof(t_stage): 20+12+1080+1 (all-u8, no padding) */
pub const PALX_SIZE_PROBE: usize = 256 * 3; /* palx: 256 t_palette entries (packed, 3 B each) */
// g_vec : 201 predmet * 316 B (verified sizeof).  Render-position globals:
// si_x/y/oldx/oldy (4x u16) + startx/y (2x u16) + poloha (u8) +
// g_old_level/miestnost/nahrane_veci (3x u16) = 19 B.
pub const G_VEC_SIZE_PROBE: usize = 201 * 316; /* 63516 */
pub const RENDER_GS_SIZE_PROBE: usize = 39; /* 37 + g_flic_playing(1) + g_flic_done(1) */
pub const MAZE_SIZE_PROBE: usize = 1 + 1080; /* maze_bl_active + g_bl[40][27] */
// REVERT-TEST PROBE: ar[] (character-sprite table, SIR_NUMS*256) and
// g_frame (GLIST border tiles, FRAME_NUMS*256) -- populated by the
// cc_load_pohyby / cc_load_frame loaders.  Not part of the shipped probe set.
pub const AR_SIZE_PROBE: usize = 52 * 256;
pub const G_FRAME_SIZE_PROBE: usize = 3 + 8 * 256; /* g_frame_sx/sy/fill + 2048 bytes */
