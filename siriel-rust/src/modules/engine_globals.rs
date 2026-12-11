//! engine_globals -- Rust DEFINITIONS of the engine flat globals that the
//! C file `engine.c` used to own. Every symbol here was previously provided
//! by engine.c; the full-RUST (zero-project-C) build defines them in Rust
//! instead, so make_c_reflib.sh can drop engine.c (and crash_handler.c) from
//! the ref lib entirely. Types mirror the `extern "C"` decls in engine_cc.rs
//! exactly (ABI + layout must match the proven C baseline); initializers are
//! copied from engine.c so the parity run stays byte-identical.

//! Only live in the full-RUST build (engine.c absent). In the all-C baseline
//! these come from engine.c, so the definitions would duplicate -> keep them
//! gated on rust_engine.
#![cfg(rust_engine)]

use core::ffi::{c_char, c_int, c_long, c_uint, c_ushort};

// The full-RUST definition of `g_flic` (below) needs the FLI decoder record
// replica that engine_cc.rs re-declares (layout matches flic.h byte-for-byte).
use crate::modules::engine_cc::FlicPlayer;
// Array-size constants that the C engine's flat globals are sized against.
// They now live (pub) in engine_cc.rs; re-export here so the definitions
// below can name them by their bare identifiers exactly as the C decls do.
use crate::modules::engine_cc::{ANIM_NUMS, NUM_TILES, VB_H, VB_W};

#[no_mangle]
#[cfg_attr(feature = "no_std", link_section = ".siriel.bss")]
pub static mut frame_rgb: [u8; 640 * 480 * 3] = [(0); 640 * 480 * 3];

#[no_mangle]
pub static mut CharDX: c_int = 0;

#[no_mangle]
pub static mut CharDY: c_int = 0;

#[no_mangle]
pub static mut acc_done_flag: c_int = 0;

#[no_mangle]
pub static mut acc_init_flag: c_int = 0;

#[no_mangle]
pub static mut acc_last: c_int = 0;

#[no_mangle]
pub static mut acc_painted: c_int = 0;

#[no_mangle]
pub static mut acc_pass: [c_char; 64] = [(0); 64];

#[no_mangle]
pub static mut aktual: c_ushort = 0;

#[no_mangle]
pub static mut anic: c_int = 0;

#[no_mangle]
#[cfg_attr(feature = "no_std", link_section = ".siriel.bss")]
pub static mut anim: [u8; ANIM_NUMS * 256] = [(0); ANIM_NUMS * 256];

#[no_mangle]
pub static mut anim_count: c_int = 0;

#[no_mangle]
pub static mut anx: [c_ushort; 256] = [(0); 256];

#[no_mangle]
#[cfg_attr(feature = "no_std", link_section = ".siriel.bss")]
pub static mut ar: [u8; 52 * 256] = [(0); 52 * 256];

#[no_mangle]
pub static mut arc_done_flag: c_int = 0;

#[no_mangle]
pub static mut basic_score: c_int = 0;

#[no_mangle]
pub static mut bloing: c_int = 0;

#[no_mangle]
pub static mut boot_done: c_int = 0;

#[no_mangle]
pub static mut clock_val: c_int = 0;

#[no_mangle]
pub static mut completer: c_int = 1;

#[no_mangle]
pub static mut death_color: c_uint = 256;

#[no_mangle]
pub static mut def_freez_time: u8 = 0;

#[no_mangle]
pub static mut def_god_time: u8 = 0;

#[no_mangle]
pub static mut dole: c_int = 0;

#[no_mangle]
pub static mut done_levels: c_int = 0;

#[no_mangle]
pub static mut es_selector: c_int = 0;

#[no_mangle]
pub static mut es_state: c_int = 0;

#[no_mangle]
#[cfg_attr(feature = "no_std", link_section = ".siriel.bss")]
pub static mut fontik: [u8; 4097] = [(0); 4097];

#[no_mangle]
pub static mut g_auto_key_pending: c_ushort = 0;

#[no_mangle]
pub static mut g_auto_run: c_int = 0;

#[no_mangle]
pub static mut g_bl: [[u8; 27]; 40] = [([(0); 27]); 40];

#[no_mangle]
pub static mut g_draw_timer_calls: c_long = unsafe { core::mem::zeroed() };

#[no_mangle]
#[cfg_attr(feature = "no_std", link_section = ".siriel.bss")]
pub static mut g_flic: FlicPlayer = unsafe { core::mem::zeroed() };

#[no_mangle]
#[cfg_attr(feature = "no_std", link_section = ".siriel.bss")]
pub static mut g_flic_block: [u8; 640 * 1024] = [(0); 640 * 1024];

#[no_mangle]
pub static mut g_flic_done: c_int = 0;

#[no_mangle]
pub static mut g_flic_playing: c_int = 0;

#[no_mangle]
pub static mut g_frame: [u8; 8 * 256] = [(0); 8 * 256];

#[no_mangle]
pub static mut g_frame_fill: u8 = 0;

#[no_mangle]
pub static mut g_frame_sx: c_uint = 0;

#[no_mangle]
pub static mut g_frame_sy: c_uint = 0;

#[no_mangle]
pub static mut g_freez_time: u8 = 0;

#[no_mangle]
pub static mut g_game_over_done: c_int = 0;

#[no_mangle]
pub static mut g_game_over_painted: c_int = 0;

#[no_mangle]
pub static mut g_god_time: u8 = 0;

#[no_mangle]
#[cfg_attr(feature = "no_std", link_section = ".siriel.bss")]
pub static mut g_handle4: [u8; 131072] = [(0); 131072];

#[no_mangle]
pub static mut g_inusable: u8 = 0;

#[no_mangle]
pub static mut g_invisible: u8 = 255;

#[no_mangle]
pub static mut g_mov: c_ushort = 0;

#[no_mangle]
pub static mut g_shut_down_siriel: c_int = 0;

#[no_mangle]
pub static mut g_step_key: c_ushort = 0;

#[no_mangle]
#[cfg_attr(feature = "no_std", link_section = ".siriel.bss")]
pub static mut g_te: [u8; NUM_TILES * 256] = [(0); NUM_TILES * 256];

#[no_mangle]
pub static mut g_time_out_calls: c_long = unsafe { core::mem::zeroed() };

#[no_mangle]
pub static mut g_time_out_drained: c_long = unsafe { core::mem::zeroed() };

#[no_mangle]
pub static mut gen: c_uint = 0;

#[no_mangle]
pub static mut gravity: c_ushort = 0;

#[no_mangle]
pub static mut help_pending_flag: c_int = 0;

#[no_mangle]
pub static mut hore: c_int = 0;

#[no_mangle]
pub static mut hra_playing: c_int = 0;

#[no_mangle]
pub static mut inv_direct_done: u8 = 0;

#[no_mangle]
pub static mut inv_done: u8 = 0;

#[no_mangle]
pub static mut inv_f: c_ushort = 1;

#[no_mangle]
pub static mut inv_init: u8 = 0;

#[no_mangle]
pub static mut inv_pending_flag: c_int = 0;

#[no_mangle]
pub static mut inv_result: u8 = 0;

#[no_mangle]
pub static mut joystick_able: c_int = 0;

#[no_mangle]
pub static mut k: c_ushort = 0;

#[no_mangle]
pub static mut klx: [c_ushort; 129] = [(0); 129];

#[no_mangle]
pub static mut lajna: [u8; 1024] = [(0); 1024];

#[no_mangle]
pub static mut last: c_ushort = 0;

#[no_mangle]
pub static mut lavo: c_int = 0;

#[no_mangle]
pub static mut level_loaded_for: c_int = 0;

#[no_mangle]
pub static mut lifting: c_int = 0;

#[no_mangle]
pub static mut maze_bl_active: c_int = 0;

#[no_mangle]
pub static mut maze_done_flag: c_int = 0;

#[no_mangle]
pub static mut menu_visits: c_int = 0;

#[no_mangle]
pub static mut menu_x: c_ushort = 4;

#[no_mangle]
pub static mut mova: c_ushort = 0;

#[no_mangle]
pub static mut movx: c_ushort = 0;

#[no_mangle]
pub static mut movy: c_ushort = 0;

#[no_mangle]
pub static mut ok: c_int = 0;

#[no_mangle]
pub static mut oldkey: c_int = 0;

#[no_mangle]
pub static mut oldpol: c_ushort = 0;

#[no_mangle]
pub static mut own: [u8; 4] = [(0); 4];

#[no_mangle]
pub static mut pad_pol: c_ushort = 0;

#[no_mangle]
pub static mut padak_pose: c_int = 0;

#[no_mangle]
#[cfg_attr(feature = "no_std", link_section = ".siriel.bss")]
pub static mut palx: [u8; 256 * 3] = [(0); 256 * 3];

#[no_mangle]
pub static mut pending_key: c_ushort = 0;

#[no_mangle]
pub static mut poloha: u8 = 0;

#[no_mangle]
pub static mut pom: c_int = 0;

#[no_mangle]
pub static mut posuv: c_int = 0;

#[no_mangle]
pub static mut pp_breaker: u8 = 0;

#[no_mangle]
pub static mut pp_close: u8 = 0;

#[no_mangle]
pub static mut pp_count: c_ushort = 0;

#[no_mangle]
pub static mut pp_done: u8 = 0;

#[no_mangle]
pub static mut pp_jump: u8 = 0;

#[no_mangle]
pub static mut pp_num: c_ushort = 0;

#[no_mangle]
pub static mut pp_pending: u8 = 0;

#[no_mangle]
pub static mut pp_return: u8 = 1;

#[no_mangle]
pub static mut pp_s: [c_char; 128] = [(0); 128];

#[no_mangle]
pub static mut pp_started: u8 = 0;

#[no_mangle]
pub static mut pp_wait_cmd: u8 = 0;

#[no_mangle]
pub static mut pp_wait_left: c_ushort = 0;

#[no_mangle]
pub static mut pp_wait_mode: u8 = 0;

#[no_mangle]
pub static mut pp_xx: c_ushort = 0;

#[no_mangle]
pub static mut pp_z: c_ushort = 0;

#[no_mangle]
pub static mut pravo: c_int = 0;

#[no_mangle]
pub static mut px: c_ushort = 4;

#[no_mangle]
pub static mut px16: c_ushort = 0;

#[no_mangle]
pub static mut py: c_ushort = 2;

#[no_mangle]
pub static mut py16: c_ushort = 0;

#[no_mangle]
pub static mut quit_pending_flag: c_int = 0;

#[no_mangle]
pub static mut resx: c_uint = 16;

#[no_mangle]
pub static mut resy: c_uint = 16;

#[no_mangle]
pub static mut rolldown: c_int = 0;

#[no_mangle]
pub static mut rolling: c_ushort = 0;

#[no_mangle]
pub static mut rollup: c_int = 0;

#[no_mangle]
pub static mut same: c_int = 0;

#[no_mangle]
pub static mut score: c_int = 0;

#[no_mangle]
pub static mut si_buf: c_ushort = 0;

#[no_mangle]
pub static mut si_oldx: c_ushort = 0;

#[no_mangle]
pub static mut si_oldy: c_ushort = 0;

#[no_mangle]
pub static mut si_x: c_ushort = 0;

#[no_mangle]
pub static mut si_y: c_ushort = 0;

#[no_mangle]
pub static mut sipkamaxx: c_ushort = 0;

#[no_mangle]
pub static mut sipkamaxy: c_ushort = 0;

#[no_mangle]
pub static mut sipkaminx: c_ushort = 0;

#[no_mangle]
pub static mut sipkaminy: c_ushort = 0;

#[no_mangle]
pub static mut sipkastep: c_ushort = 0;

#[no_mangle]
pub static mut sizex: c_uint = 0;

#[no_mangle]
pub static mut sizey: c_uint = 0;

#[no_mangle]
pub static mut smart_jump: c_int = 0;

#[no_mangle]
pub static mut sprava: [u8; 32] = [(0); 32];

#[no_mangle]
pub static mut startx: c_ushort = 0;

#[no_mangle]
pub static mut starty: c_ushort = 0;

#[no_mangle]
pub static mut step_count: c_long = unsafe { core::mem::zeroed() };

#[no_mangle]
pub static mut step_in_state: c_int = 0;

#[no_mangle]
pub static mut tolerancia: u8 = 0;

#[no_mangle]
pub static mut use_lift: c_int = 0;

#[no_mangle]
#[cfg_attr(feature = "no_std", link_section = ".siriel.bss")]
pub static mut video_buffer: [u8; VB_W * VB_H] = [(0); VB_W * VB_H];

#[no_mangle]
pub static mut wait_point: c_ushort = 0;

#[no_mangle]
pub static mut win_now_flag: c_int = 0;

#[no_mangle]
pub static mut zivoty: c_int = 0;
