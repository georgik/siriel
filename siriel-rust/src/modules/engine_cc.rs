//! engine_cc — port of `siriel-c/src/c/engine_cc.c`: the engine's *pure-logic*
//! `cc_*` accessors, split OUT of `engine.c` so they can be ported to Rust as
//! their own module (engine_cc), one file at a time, exactly like the 8
//! game_menu sub-menu splits.
//!
//!   cc_zisti_vec         -- recompute the pointed-at object (g_mov), no side
//!                           effects.  Called by game_menu_inventory's
//!                           menu_step after a picked-up item is dropped back
//!                           into the room.
//!   cc_own / cc_set_own  -- inventory-slot ownership (own[1..3]).
//!   cc_get_si / cc_set_si -- avatar tile position (si.x / si.y).
//!   cc_get_pxpy          -- the avatar feet offset (px / py, AKTIV35.PAS).
//!   cc_set_poloha / cc_get_poloha -- panak pose frame.
//!   cc_pp_set_key        -- TEST HOOK: inject the captured DOS key word.
//!   cc_set_death_color   -- recycle-draw ghost colour.
//!   cc_clear_bitmap      -- zero the back buffer (fb_vfill(0)).
//!
//! These accessors touch ONLY the flat engine globals declared `extern` in
//! siriel.h (si_x/si_y/px/py/px16/py16/poloha/own[]/g_step_key/death_color)
//! plus g_vec/g_miestnost/g_nahrane_veci/g_mov.  They call NO engine-internal
//! static functions (the entangled ones -- cc_use_vec, cc_reprint_predmet,
//! cc_draw_inventar, cc_put_obj_sprite, cc_ar_*,
//! cc_hra_step, engine_step -- stay in engine.c), so they split cleanly.
//! cc_zhasni_vec is a pure `v->visible = 0` accessor and IS ported here
//! (split out of engine.c into this module).
//!
//! FAITHFULNESS CONTRACT
//!   * engine_cc.c is the reference.  Each accessor must read/write the SAME
//!     flat globals the gameplay code uses and reproduce the C arithmetic
//!     exactly (u16 wrap-around on the position sums, the g_mov detection
//!     loop, the own[1..3] bounds checks), so engine.c's state 21/23 observes
//!     identical behaviour.
//!
//! ARCHITECTURE
//!   * Module-level: `rust=["engine_cc"]` drops the ENTIRE engine_cc.c from
//!     the ref lib, so ALL its exports must be provided by Rust.  engine.c
//!     keeps its own definitions of the flat globals (now non-static) and of
//!     the entangled cc_* accessors; this file re-exports the split ones.
//!     Internal linkage per TU => no symbol clash.
//!   * The whole module is gated by `#![cfg(rust_engine_cc)]`: when the module
//!     is still C, this file is inert and the C symbols win.

#![cfg(rust_engine_cc)]
#![allow(dead_code)]
#![allow(unused)]
#![allow(non_upper_case_globals)]

use core::ffi::{c_char, c_int, c_ushort};
use core::ffi::{c_long, c_uint};
use core::ptr;

// no_std seam: the run loop + rendering are portable
// byte math; only the DBG_*/ENGINE_DEBUG/SIRIEL_AUTO_RUN harness hooks below
// are std-only and cfg-gated out.  `format!`/`vec!`/`Vec` come from `alloc`
// (lib.rs pulls in `extern crate alloc` with the no_std feature).
#[cfg(feature = "no_std")]
use alloc::{format, vec, vec::Vec};
// alloc_zeroed: std::alloc on desktop, alloc::alloc under no_std (core::alloc
// has Layout but not the convenience allocator fns).
#[cfg(feature = "no_std")]
use alloc::alloc::alloc_zeroed;
#[cfg(not(feature = "no_std"))]
use std::alloc::alloc_zeroed;

// Debug-env hook: desktop reads the real environment; under no_std every
// DBG_* / ENGINE_DEBUG probe is inert (no env).  Used for the is_ok() probe
// patterns; the fs::write/String/set_var harness blocks are cfg-gated whole.
#[cfg(not(feature = "no_std"))]
unsafe fn dbg_env_on(name: &str) -> bool {
    std::env::var(name).is_ok()
}
#[cfg(feature = "no_std")]
unsafe fn dbg_env_on(_name: &str) -> bool {
    false
}

// 8-bit back-buffer geometry (engine.c: FBW=640 FBH=480, VBUFSZ=FBW*FBH).
// Module-level `usize` so the video_buffer extern array type [u8; VB_W*VB_H]
// and the blitter index math share one set of constants.
pub const VB_W: usize = 640;
pub const VB_H: usize = 480;

// ---- shared symbols ---------------------------------------------------
// Declared `extern "C"` so this links against engine.c's definitions (still C
// here: only the split accessors are ported).  The flat globals live in
// engine.c; g_vec / g_miestnost / g_nahrane_veci / g_mov too.
extern "C" {
    // The object array (g_vec[1..200], g_vec[0] a guard slot), the current
    // room, the carried-object count, the pointed-at object.
    #[allow(private_interfaces)]
    pub static mut g_vec: [TPredmet; 201];
    pub static mut g_miestnost: c_ushort;
    pub static mut g_nahrane_veci: c_ushort;
    pub static mut g_mov: c_ushort;

    // The exposed engine-internal FLAT STATE (engine.c, non-static).
    pub static mut si_x: c_ushort;
    pub static mut si_y: c_ushort;
    pub static mut si_oldx: c_ushort;
    pub static mut si_oldy: c_ushort;
    pub static mut px: c_ushort;
    pub static mut py: c_ushort;
    pub static mut px16: c_ushort;
    pub static mut py16: c_ushort;
    pub static mut poloha: u8;
    pub static mut own: [u8; 4];
    pub static mut g_step_key: c_ushort;
    pub static mut death_color: c_uint;

    // The GLIST menu-box frame + metadata (engine.c, exposed for the
    // cc_draw_menu_frame port). cc_load_frame() still carves the 8
    // border tiles into g_frame; cc_draw_menu_frame() reads them.
    pub static mut g_frame: [u8; 8 * 256];
    pub static mut g_frame_fill: u8;
    pub static mut g_frame_sx: c_uint;
    pub static mut g_frame_sy: c_uint;

    // The DAT resource file name the sprite loaders read from ('MAIN.DAT').
    // Defined in load235_p2.rs (the Rust copy of the C `char g_input_file[16]`
    // from siriel.h); cc_load_pohyby / cc_load_frame read it (never write).
    pub static g_input_file: [u8; 16];

    // Cross-module functions the ported engine_init_core() calls.  Declared as
    // extern "C" (NOT via the module path) so the symbol resolves whether the
    // backing module is Rust (load235::load_config / sound::Initsbx, #[no_mangle])
    // or still C (load235.c / sound.c) -- i.e. in any module configuration, not
    // just the full-RUST one.
    pub fn load_config();
    // open the audio device early (sound.c / sound.rs)
    pub fn Initsbx();

    // Maze discovery map + runtime freeze/god timers (engine.c, exposed
    // non-static for the cc_use_vec port).  use_vec's funk=11 (MAP reveal/hide)
    // reads maze_bl_active and writes g_bl[f][ff]; funk=19 sets g_freez_time /
    // g_god_time.  print_texture() (engine.c) still reads them each frame.
    // g_bl is array[MIE_X+2][MIE_Y+1] == [u8;27][40] (siriel.h t_stage layout).
    pub static mut g_freez_time: u8;
    pub static mut g_god_time: u8;
    pub static mut maze_bl_active: c_int;
    pub static mut g_bl: [[u8; 27]; 40];
    // The current level's map grid (load235_p2.rs defines `st`).  use_vec's
    // funk=6 sets st.mie[f][ff+1] = inf5 (a new texture index).
    pub static mut st: TStage;

    // Rendering-core globals (engine.c, exposed non-static for the font-core
    // / blitter port).  font_draw_str / real_length read the current DAT font
    // (fontik[1..4096] + CharDX/CharDY/posuv); the blitters write the 8-bit
    // back buffer video_buffer[640*480].  These are the SAME C symbols
    // engine.c / engine_cc.c use, so the Rust copies observe identical state.
    pub static mut video_buffer: [u8; VB_W * VB_H]; /* 640*480 == 307200 */
    pub static mut fontik: [u8; 4097]; /* DAT font bitmap, 1-based */
    pub static mut CharDX: c_int; /* character width          */
    pub static mut CharDY: c_int; /* character height         */
    pub static mut posuv: c_int; /* startchar: glyph of '0'  */

    // TEST-PROBE: the 8-bit back buffer dump is PORTED (engine_cc.c / this file).
    // cc_dbg_video_buffer_dump -- see the #[no_mangle] copy after cc_dbg_maze_dump.

    // ---- shared rendering core (engine.c, now non-static externs) --------
    // cc_draw_inventar / cc_put_obj_sprite / cc_put_char_cell call these.
    // cc_rectangle2 / putseg2 are PORTED locally; putseg2_ar /
    // cc_ar / putseg2_rev are PORTED here -- see the #[no_mangle]
    // copies after cc_rectangle2 below.
    // ar[] -- the ^long_panak character-sprite table (SIR_NUMS=52 cells,
    // 52*256 bytes).  The C-C global, bound so cc_ar() can return its ptr.
    pub static mut ar: [u8; 52 * 256];

    // HUD + sprite-table globals (engine.c, exposed non-static).
    pub static mut resx: c_uint;
    pub static mut resy: c_uint;
    pub static mut g_handle4: [u8; 131072]; /* HANDLE4_CELLS(512) * 256 */

    // Anim-table rendering core (engine.c, exposed non-static).  cc_print_
    // predmet2 reads the anim-frame base (anic/bloing), the 4-frames/object
    // table (anx[obr]) and the anim sprite sheet (anim) to draw animated
    // objects.  anx[] is constant (load_anim_def: anx[fm]=fm*4).
    pub static mut anic: c_int;
    pub static mut bloing: c_int;
    pub static mut anx: [c_ushort; 256];
    pub static mut anim: [u8; ANIM_NUMS * 256];

    // Language index + the TX(g_ja,n) translation table (load235.rs).
    pub static mut g_ja: u8;
    pub static g_tx: [[[u8; 21]; 27]; 2];
    pub static g_tx2: [[[u8; 26]; 4]; 2]; /* TX2(ja,n) == g_tx2[ja-1][n-1] */

    // HUD BAR state -- exposed non-static in engine.c (HUD slice) so the Rust
    // bar functions can read and (for score/basic_score) animate them.
    pub static mut score: c_int; /* current score              */
    pub static mut basic_score: c_int; /* animated score (vypis_skore) */
    pub static mut zivoty: c_int; /* lives                      */
    pub static mut g_draw_timer_calls: c_long; /* TEST: draw_timer() calls */

    // The DAT/level config (siriel.h t_config).  draw_timer() reads .timer.
    pub static mut g_cfg: t_config;

    // Sound helpers (sound.rs) -- the score count-up fires the credit sound.
    pub fn pust(snd: c_int);
    // pust2 -- pust + key-flush (sound.rs).  strata_zivota() (life-loss) plays
    // the "strata" block via pust2 so the input key is flushed afterwards.
    pub fn pust2(n: c_int);
    pub fn soundplaying(num: c_int) -> c_int;
    // Sound helpers (sound.rs) -- accomplished()/accomplish() play the
    // success/acces blocks via reload_sound + pust; sound_enabled() gates them.
    pub fn sound_enabled() -> c_int;
    pub fn reload_sound(num: c_int, dat: *const c_char, meno: *const c_char);
    // Engine.c transition/life coordinators -- PORTED TO THIS MODULE
    // (level-transition slice). use_vec() calls strata_zivota()
    // (danger check) and transfer_to_new_stage() (funk=14 door); the Rust
    // #[no_mangle] copies below are the one the build provides
    // (defined locally as #[no_mangle] extern "C" in this module, so they are
    // NOT declared here -- declaring them would be a duplicate-name error).
    // load235 -- map load/save (load235_p3.rs).  go_to_new_stage / cc_gomap
    // (the level-transition port) call these.
    pub fn save_map(n: u8);
    pub fn load_map(n: u8);
    // engine.c engine-internal globals -- were `static` (engine.c), made
    // non-static extern for the level-transition port.  aktual = current map
    // slot; def_freez_time / def_god_time are the default freeze/god timers
    // strata_zivota restores on life loss.  NOTE: the C symbol is spelled
    // `aktual` (engine.c) -- the Rust extern must match exactly.
    pub static mut aktual: c_ushort;
    pub static mut def_freez_time: u8;
    pub static mut def_god_time: u8;
    // Sound.rs effect trigger (funk=19 MRAZAK/GOD/MIX plays the object's sound).
    pub fn pust_extra(n: c_int);
    // cc_reprint_predmet -- redraw the whole scene (engine.c: cc_print_predmet2).
    // use_vec() funk=13 calls it after darkening/revealing a level's objects.
    // PORTED TO THIS MODULE: defined locally as #[no_mangle] below,
    // so it is NOT declared here -- declaring it would be a duplicate-name error.

    // ---- cc_acc dialog family (engine.c, split into engine_cc) -----------
    // Shared state the acc family reads/writes (non-static externs in engine.c).
    pub static mut acc_init_flag: c_int;
    pub static mut acc_done_flag: c_int;
    pub static mut acc_last: c_int;
    pub static mut acc_painted: c_int;
    pub static mut acc_pass: [c_char; 64]; /* next-level password */
    pub static mut g_game_over_painted: c_int;
    pub static mut g_game_over_done: c_int;

    // NOTE: cc_acc_init_flag() is PORTED below (engine_cc.c: `return
    // acc_init_flag`) rather than `extern` -- engine.c only *declares* it
    // extern, and the all-C copy (engine_cc.c) is dropped in the full-RUST
    // build, so the Rust side must define it.

    // Level-finished coordinator + next-level selection (load235.c, Rust).
    pub static mut g_the_koniec: c_int;
    pub static mut g_level_dat: *const c_char;
    pub static mut g_old_level: u8;
    // The level table (siriel.h t_levels).  acc_init reads lev[old+1].subor.
    pub static mut g_levely: *mut t_levels;

    // DAT/level block access (load235.c, Rust).  Not in a header, re-declared.
    pub fn load_level_block(
        dat: *const c_char,
        sub: *const c_char,
        buf: *mut u8,
        bufsz: c_int,
    ) -> c_int;
    pub fn load_level_map(dat: *const c_char, sub: *const c_char);
    pub fn level_field(
        buf: *const u8,
        field: *const c_char,
        out: *mut c_char,
        outsz: c_int,
    ) -> c_int;
    pub fn out_string(s: *mut c_char, sz: c_int) -> *mut c_char;

    // ---- movement globals (GAME.INC / SI35.PAS / GEO.PAS) -----------------
    // Exposed non-static in engine.c for the "hra_step" (movement) slice.
    // klx[] is the physical-key table (GEO.PAS); the sipka_* bounds + the
    // joystick flags drive the avatar stepping.
    pub static mut klx: [c_ushort; 129];
    pub static mut joystick_able: c_int;
    pub static mut tolerancia: u8;
    pub static mut hore: c_int;
    pub static mut dole: c_int;
    pub static mut lavo: c_int;
    pub static mut pravo: c_int;
    pub static mut sipkaminx: c_ushort;
    pub static mut sipkaminy: c_ushort;
    pub static mut sipkamaxx: c_ushort;
    pub static mut sipkamaxy: c_ushort;
    pub static mut sipkastep: c_ushort;
    pub static mut last: c_ushort; /* last sipka_fake direction */
    pub static mut movx: c_ushort; /* avatar half-width in tiles  */
    pub static mut movy: c_ushort;
    pub static mut mova: c_ushort; /* avatar full width in tiles  */
    pub static mut gravity: c_ushort; /* LOAD235 config: fall step   */
    pub static mut rolling: c_ushort; /* auto-roll (jump) window     */
    pub static mut smart_jump: c_int;
    pub static mut ok: c_int; /* level-won flag (zisti_vec)  */
    pub static mut completer: c_int; /* completion requirement      */

    // The run-loop / step-machine state (GAME.INC cc_hra_step family).
    // anic/bloing are already declared above (the rendering core); the
    // movement slice shares them for the anim_count parity in panak().
    pub static mut anim_count: c_int; /* SI35.PAS animation counter  */
    pub static mut step_count: c_long; /* total gameplay steps        */
    pub static mut rollup: c_int; /* auto-roll / jump window     */
    pub static mut rolldown: c_int; /* grounded flag               */
    pub static mut oldkey: c_int; /* latched horizontal pose     */
    pub static mut pom: c_int; /* idle-pose timer             */
    pub static mut lifting: c_int; /* in-a-lift flag              */
    pub static mut use_lift: c_int;
    pub static mut same: c_int; /* smart-jump streak           */
    pub static mut oldpol: c_ushort; /* previous pose               */
    pub static mut pad_pol: c_ushort; /* parachute fall counter      */
    pub static mut padak_pose: c_int;
    pub static mut win_now_flag: c_int;
    pub static mut arc_done_flag: c_int;
    pub static mut maze_done_flag: c_int;
    pub static mut quit_pending_flag: c_int;
    pub static mut help_pending_flag: c_int;
    pub static mut inv_pending_flag: c_int;
    pub static mut g_auto_key_pending: c_ushort; /* pending DOS key word */
    pub static mut g_time_out_calls: c_long;
    pub static mut g_time_out_drained: c_long;
    pub static mut g_shut_down_siriel: c_int;
    // The last key word read this step.  Named `cc_k` in Rust (the C symbol is
    // `k`) to avoid clashing with the many `let k` / `fn(k)` locals in the
    // accessor slice below; `#[link_name]` binds it to C's `k`.
    #[link_name = "k"]
    pub static mut cc_k: c_ushort; /* last key read this step   */
    pub static mut k: c_ushort; /* scratch key word (GAME.INC) */
    pub static mut g_restart: c_int; /* game restart flag         */
    pub static mut si_buf: c_ushort; /* avatar recycle buffer     */
    // g_te -- the ^te tile table (po/po3 -> getcol).  NUM_TILES=190, 16x16.
    pub static mut g_te: [u8; NUM_TILES * 256];
    // palx -- the 256-entry DAT palette (t_palette = {r,v,b}, 3 B each, 768 B
    // total).  cc_dbg_palx_dump copies it byte-for-byte for the render-gap
    // oracle; frame_rgb = palx[video_buffer[i]] in the (still C) fb_expand.
    pub static mut palx: [u8; 256 * 3];
    // The current level's map grid bounds are MIE_X/MIE_Y (defined below).
    // g_invisible / g_inusable -- st.mie thresholds (engine.c).
    pub static mut g_invisible: u8;
    pub static mut g_inusable: u8;

    // ---- movement functions (defined in engine.c / menu.c) ----------------
    // getcol -- PORTED TO engine_cc: fetch a tile colour (po/po3
    // use it).  The #[no_mangle] copy lives after cc_rectangle2 below.
    // check_visible -- PORTED TO engine_cc: recompute each object's
    // visibility from g_bl.  The #[no_mangle] copy lives after cc_rectangle2.
    // info_ret_set -- menu.c: set the Info return state (help_in_game).
    pub fn info_ret_set(v: c_int);

    // ---- run-loop globals (engine.c, non-static extern) ----------------
    // Needed by the ported engine_step_core() state machine (the engine_step
    // slice) plus the loaders / FLI play / draw_state split below.  These are
    // NOT in a header, so the split copy re-declares them here -- exactly like
    // the movement-port externs above.
    pub static mut es_state: c_int;
    pub static mut es_selector: c_int;
    pub static mut gen: c_uint;
    pub static mut hra_playing: c_int; /* GAME.INC: hra running flag */
    pub static mut pending_key: c_ushort;
    pub static mut boot_done: c_int;
    pub static mut level_loaded_for: c_int;
    pub static mut done_levels: c_int;
    pub static mut step_in_state: c_int;
    pub static mut g_auto_run: c_int;
    // engine_set_clock / engine_init (ported) write these; now non-static externs.
    pub static mut clock_val: c_int;
    pub static mut menu_visits: c_int;

    // FLI intro animation state (engine.c).
    pub static mut g_flic_playing: c_int;
    pub static mut g_flic_done: c_int;
    pub static mut g_flic_block: [u8; 640 * 1024];
    // flic_player_t g_flic -- the replica is defined below (private to flic.rs).
    pub static mut g_flic: FlicPlayer;

    // objective text (hra_init) + START position (strata_zivota) + the
    // 640x480 24-bit framebuffer (FB_RGB = 640*480*3).
    pub static mut sprava: [u8; 32];
    pub static mut startx: c_ushort;
    pub static mut starty: c_ushort;
    // frame_rgb linkage is build-dependent:
    //   * all-C baseline (not rust_engine): engine.c owns frame_rgb under the
    //     FPC-mangled name U_$VIDBASE_$$_FRAMERGB, so link_name binds to it.
    //   * full-RUST build (rust_engine): engine_globals.rs defines frame_rgb
    //     under the plain name, so the plain extern decl is used instead.
    #[cfg(not(rust_engine))]
    #[link_name = "U_$VIDBASE_$$_FRAMERGB"]
    pub static mut frame_rgb: [u8; 640 * 480 * 3];
    #[cfg(rust_engine)]
    pub static mut frame_rgb: [u8; 640 * 480 * 3];

    // HUD scratch line (cc_stvorec2 / getseg share it) + arcade wait window.
    pub static mut lajna: [u8; 1024];
    pub static mut wait_point: c_ushort;

    // characteristic cell size (set by init_charakter, used by the ported
    // karakter/init_charakter/vypni_charakter blitters). Extern to
    // engine.c's static definition so the all-C and full-RUST copies match.
    pub static mut sizex: c_uint;
    pub static mut sizey: c_uint;

    // DAT disk scan count (load235) + level-succeeded flag (engine.c).
    pub static mut g_num_disks: c_ushort;
    pub static mut g_sace: c_int;

    // state-23 inventory / [TEXT]-dialog globals (engine.c, shared with
    // game_menu_inventory.rs).  engine_step_core() (state 23) reads/writes them.
    pub static mut inv_init: u8;
    pub static mut inv_done: u8;
    pub static mut inv_direct_done: u8;
    pub static mut pp_started: u8;
    pub static mut pp_done: u8;
    pub static mut pp_pending: u8;
    pub static mut pp_num: c_ushort;
    pub static mut pp_z: c_ushort;
    pub static mut pp_return: u8;

    // ---- extern-staying render helpers (engine.c) ---------------------
    // draw_state() / play_ani() (ported below) call these.  getseg is
    // PORTED locally.
    // help_line1/2 / draw_panak / draw_padak are PORTED.
    // cc_line / cc_stvorec2 / check_visible / print_texture are PORTED
    // draw_it / cc_draw_gif_block_pub / cc_dump_gif_block_dat /
    // cc_draw_gif_block_dat are PORTED as #[no_mangle] copies
    // (engine.c keeps only extern decls); cc_draw_gif_block is private.
    // fb_expand is PORTED locally -- the parity harness re-expands.

    // ---- split-out loader / dialog entry points -----------------------
    // mov_string -- load235: split "<FLIBLOCK>,<SND>" into two tokens.
    pub fn mov_string(src: *const c_char, dst: *mut c_char, dstsz: c_int, poradie: *mut c_ushort);
    // LoadSounds -- sound.c: decode every sound block (engine.c stays C).
    pub fn LoadSounds();
    pub fn load_basic_config();

    // intro-menu (menu.rs).
    pub fn show_intro_page();
    pub fn choice_init();
    pub fn choice_step();
    pub fn menu_ch_done() -> u8;
    pub fn choice_result() -> u8;
    pub fn menu_item_key(f: c_int) -> c_ushort;

    // level selector (game_menu_select_level.rs).
    pub fn select_level_init();
    pub fn select_level_step();
    pub fn select_level_done() -> u8;
    pub fn select_level_result() -> u8;
    pub fn select_level_reset();
    pub fn select_level_init_done() -> u8;

    // password (game_menu_password.rs).
    pub fn level_needs_password(level: u8, pw_out: *mut c_char, pw_sz: c_int) -> c_int;
    pub fn password_init();
    pub fn password_step();
    pub fn password_done() -> u8;
    pub fn password_ok() -> u8;
    pub fn password_reset();
    pub fn password_init_done() -> u8;

    // objective dialog (game_menu_briefing.rs).
    pub fn briefing_init();
    pub fn briefing_step();
    pub fn briefing_finished() -> u8;
    pub fn briefing_reset();
    pub fn briefing_init_done() -> u8;

    // info / help (game_menu_info.rs).
    pub fn info_init();
    pub fn info_step();
    pub fn info_finished() -> u8;
    pub fn info_reset();
    pub fn info_ret_get() -> c_int;
    pub fn info_init_done() -> u8;

    // hi-scores (game_menu_show_hi_score.rs).
    pub fn show_hi_score_init();
    pub fn show_hi_score_step();
    pub fn show_hi_score_done() -> u8;
    pub fn hi_score_reset();
    pub fn hi_score_init_done() -> u8;

    // quit confirm (game_menu_quit.rs).
    pub fn quit_confirm_init();
    pub fn quit_confirm_step();
    pub fn quit_confirm_done() -> u8;
    pub fn quit_confirm_result() -> u8;
    pub fn quit_confirm_reset();
    pub fn quit_confirm_init_done() -> u8;

    // inventory overlay / [TEXT] dialog (game_menu_inventory.rs).
    pub fn menu_init();
    pub fn menu_step();
    pub fn pouzi_predmet_step();

    // ---- FLI decoder (flic.rs) + DAT block access (datx.rs) -----------
    pub fn flic_init(p: *mut FlicPlayer, data: *const u8, size: c_int) -> c_int;
    pub fn flic_done(p: *mut FlicPlayer);
    pub fn flic_step(p: *mut FlicPlayer) -> c_int;
    pub fn flic_frame(p: *const FlicPlayer) -> *const u8;
    pub fn flic_pal(p: *const FlicPlayer) -> *const TPalette;
    pub fn flic_w(p: *const FlicPlayer) -> c_int;
    pub fn flic_h(p: *const FlicPlayer) -> c_int;
    pub fn dat_load_array(
        sub: *const c_char,
        kluc: *const c_char,
        buf: *mut u8,
        bufsz: c_int,
    ) -> c_int;
    // dat_block_size -- the BLOCKX.GetBlockFile size probe the GIF decoder
    // uses to malloc the exact block before dat_load_array fills it.
    pub fn dat_block_size(sub: *const c_char, kluc: *const c_char) -> c_int;
    // val -- the DOS `val()` word parser (load235_p1.rs).  font_load_block uses
    // it to turn each font-header token (fdlzka / fx / fy / ftransf) into a c_long.
    pub fn val(s: *const c_char, out: *mut c_long) -> c_int;
    // load_palette_block -- the DAT PALETA loader (datx.rs).  load_real_palette
    // calls it with ">PALETA" to unpack the 768-byte palette into palx.
    pub fn load_palette_block(sub: *const c_char, kluc: *const c_char, palx: *mut TPalette);
}

// NUM_TILES / SIR_NUMS -- the tile table / character-sheet sizes (engine.c).
pub const NUM_TILES: usize = 190; /* g_te = NUM_TILES * 256 bytes  */
pub const SIR_NUMS: usize = 52; /* ar   = SIR_NUMS  * 256 bytes  */
pub const FRAME_NUMS: usize = 8; /* g_frame = FRAME_NUMS * 256 bytes (GLIST border tiles) */

// Re-declare c_char for the TPredmet zas[] field (C `char`).
use core::ffi::c_char as _c_char;

// ---- small macros to read / write the C-owned extern statics --------
macro_rules! rd {
    ($s:ident) => {
        unsafe { ptr::addr_of!($s).read() }
    };
}
macro_rules! wr {
    ($s:ident, $val:expr) => {
        unsafe { ptr::addr_of_mut!($s).write($val) }
    };
}

// ---------------------------------------------------------------------------
// C-record replicas (must match the C layout byte-for-byte, hence
// #[repr(C)]).
// ---------------------------------------------------------------------------

// predmet -- the Siriel on-screen object record (matches load235's
// TPredmet / siriel.h predmet).  Needed to read/write g_vec[] fields.
#[repr(C)]
#[derive(Copy, Clone)]
struct TPredmet {
    len: u8,
    c: [u8; 5],
    x: u16,
    y: u16,
    x2: u16,
    y2: u16,
    x1: u16,
    y1: u16,
    mie: u16,
    st: u16,
    take: u16,
    obr: u16,
    inf1: u16,
    inf2: u16,
    inf3: u16,
    inf4: u16,
    inf5: u16,
    inf6: u16,
    funk: u16,
    anim: u16,
    inf7: u16,
    ox: u16,
    oy: u16,
    oox: u16,
    ooy: u16,
    cislo: u16,
    z1: u8,
    z2: u8,
    useanim: u8,
    change: u8,
    visible: u8,
    smer: u8,
    zas: [u8; 256],
}

// MIE_X / MIE_Y -- the st.mie grid bounds (siriel.h).  use_vec's funk=6 writes
// st.mie[f][ff+1] and funk=11 walks g_bl[f][ff]; the bounds guard both loops.
pub const MIE_X: usize = 38; /* st.mie cols 0..MIE_X (MIE_X+2 padded row)  */
pub const MIE_Y: usize = 26; /* st.mie rows 0..MIE_Y (MIE_Y+1 padded col)  */

// t_stage -- the current level's map grid (st.mie is array[0..39][0..26]).
// Matches load235_p1.rs / game_menu_inventory.rs byte-for-byte; use_vec's
// funk=6 writes st.mie[f][ff+1] = inf5 (a new texture index).
#[repr(C)]
#[derive(Copy, Clone)]
struct TStage {
    meno: [u8; 20],
    obr: [u8; 12],
    mie: [[u8; 27]; 40],
    stav: u8,
}

// t_config -- the DAT/level config record (siriel.h).  Only .timer is read by
// the HUD draw_timer(), but the full replica keeps the pointer valid.  Layout
// matches the C struct byte-for-byte (timer is at offset 886, a u16).
#[repr(C)]
#[derive(Copy, Clone)]
struct t_config {
    zvuk: c_int,
    cfg_present: c_int,
    snd_credit: [u8; 12],
    snd_zober: [u8; 12],
    zvukovy_subor: [u8; 16],
    anim_file: [u8; 16],
    snd_port: [u8; 12],
    start_miestnost: [u8; 24],
    textura: [u8; 16],
    veci: [u8; 16],
    anim_def: [u8; 16],
    snd_objav: [u8; 12],
    snd_start: [u8; 12],
    snd_strata: [u8; 12],
    snd_koniec: [u8; 12],
    snd_succes: [u8; 12],
    snd_acces: [u8; 12],
    snd_zmizni: [u8; 12],
    snd_intro: [u8; 12],
    intro_obr: [u8; 16],
    snd_appear: [u8; 12],
    snd_theend: [u8; 12],
    outro_obr: [u8; 16],
    snd_score: [u8; 12],
    snd_zivot: [u8; 12],
    snd_maze: [u8; 12],
    flik_start: [u8; 32],
    flik_end: [u8; 32],
    msg: [[u8; 81]; 6],
    timer: u16,
    fli_abile: c_int,
    ja_set: c_int,
    scroll_sub: [u8; 16],
    vec_opt: [u8; 16],
    text_opt: [u8; 16],
    floor_opt: [u8; 16],
    test: c_int,
    mapx: [u8; 16],
    firstmap: [u8; 16],
    crc_checking: c_int,
    inicializacna_pauza: u16,
    snd_fireball: [u8; 12],
    snd_fir: [u8; 12],
    use_joystick: c_int,
    font: [u8; 16],
    snd_change: [u8; 12],
    scan_x1: u8,
    scan_x2: u8,
    scan_y1: u8,
    scan_y2: u8,
    gravity: u16,
    smart_jump: c_int,
    zvuky: [[u8; 16]; 17],
    start_stage: u8,
    freez_time: u8,
    unfreez_sound: u8,
    god_time: u8,
    ungod_sound: u8,
    start_action: u8,
}

// ---------------------------------------------------------------------------
// FLI decoder record replicas.  FlicPlayer / TPalette are private to flic.rs,
// so the engine_step slice re-declares them here (#[repr(C)]) to read the
// period / frame_count / cur / steps / width / height fields that render_flic_frame
// and engine_step_core (state 21 FLI handling) touch.  Layout matches flic.h
// byte-for-byte (see the C definition in siriel-c/src/c/flic.h).
// ---------------------------------------------------------------------------

// JxGRAF t_palette = record r, v, b : byte; end;  (packed, 3 B).
#[repr(C)]
#[derive(Copy, Clone, Default)]
struct TPalette {
    r: u8,
    v: u8,
    b: u8,
}

// flic_player_t -- the C engine allocates this (extern g_flic) and passes a
// pointer in, so the layout must match flic.h exactly (pointer fields sit at
// fixed offsets).
// pub so engine_globals.rs (the full-RUST definition of `g_flic`) can name this
// replica.  Layout matches flic.h byte-for-byte (see flic.rs's own replica).
#[repr(C)]
#[derive(Copy, Clone)]
pub struct FlicPlayer {
    data: *const u8,
    size: c_int,
    width: c_int,
    height: c_int,
    depth: c_int,
    speed: c_int,
    frame_count: c_int,
    period: c_int,
    steps: c_int,
    cur: c_int,
    done: c_int,
    buf: *mut u8,
    prev: *mut u8,
    have_buf: c_int,
    pal: [TPalette; 256],
}

// ---------------------------------------------------------------------------
// Split-out accessors (mirror engine_cc.c exactly).
// ---------------------------------------------------------------------------

/// cc_zisti_vec -- recompute the pointed-at object (g_mov) WITHOUT the
/// use_vec / accomplish side effects.  The full zisti_vec() has gameplay side
/// effects (Y-pickup, score, take=3 win); the menu only needs the mov-detection
/// half.  Faithful port: px16/py16 = px+12 / py+12 (u16, as in C), then the
/// 1..g_nahrane_veci scan for an object of the current room under the avatar's
/// 16x16 feet box.  The position sums are computed in u32 to mirror C's
/// unsigned-short->int promotion exactly (no 16-bit wraparound at screen
/// coordinates, so the result equals C's).
#[no_mangle]
pub extern "C" fn cc_zisti_vec() {
    // px16 = px + 12, py16 = py + 12  (C: `(unsigned short)(px + 12)`).
    let px16v: u16 = ((rd!(px) as u32) + 12) as u16;
    let py16v: u16 = ((rd!(py) as u32) + 12) as u16;
    wr!(px16, px16v);
    wr!(py16, py16v);

    // vecicka (found) + clr (cleared) are local booleans.
    let mut vecicka: u16 = 0;
    let mut clr: u16 = 0;
    let mut mov: u16 = 0;

    let si_xv = rd!(si_x);
    let si_yv = rd!(si_y);
    let pxv = rd!(px);

    // yy = (si_y + py > 14) ? si_y + py - 14 : 0   (C: unsigned short result).
    let yy: u16 = if (si_yv as u32) + (pxv as u32) > 14 {
        ((si_yv as u32) + (pxv as u32) - 14) as u16
    } else {
        0
    };
    // xx = (si_x + px > 14) ? si_x + px - 14 : 0.
    let xx: u16 = if (si_xv as u32) + (pxv as u32) > 14 {
        ((si_xv as u32) + (pxv as u32) - 14) as u16
    } else {
        0
    };

    let nahn = rd!(g_nahrane_veci);
    let room = rd!(g_miestnost);
    // Immutable borrow of the object array for the scan (we only read it).
    let gv: &[TPredmet; 201] = unsafe { &*ptr::addr_of!(g_vec) };
    let mut f: u16 = 1;
    while f <= nahn {
        let mv = &gv[f as usize];
        if mv.mie == room
            && ((si_xv as u32) + (px16v as u32)) >= (mv.x as u32)
            && (xx as u32) <= (mv.x as u32)
            && (yy as u32) <= (mv.y as u32)
            && ((si_yv as u32) + (py16v as u32)) >= (mv.y as u32)
        {
            vecicka = 1;
            clr = 1;
            mov = f;
            break;
        } else {
            mov = 0;
        }
        f += 1;
    }

    if vecicka == 0 && clr != 0 {
        clr = 0;
        mov = 0;
    }
    wr!(g_mov, mov);
}

/// cc_own -- inventory-slot ownership (own[1..3]); 0 outside the range.
#[no_mangle]
pub extern "C" fn cc_own(f: c_int) -> c_ushort {
    if f >= 1 && f <= 3 {
        rd!(own)[f as usize] as c_ushort
    } else {
        0
    }
}

/// cc_set_own -- set inventory-slot ownership (own[1..3]); no-op outside range.
#[no_mangle]
pub extern "C" fn cc_set_own(f: c_int, v: u8) {
    if f >= 1 && f <= 3 {
        rd!(own)[f as usize] = v;
    }
}

/// cc_get_si -- return the avatar tile position (si.x / si.y).
#[no_mangle]
pub extern "C" fn cc_get_si(x: *mut c_ushort, y: *mut c_ushort) {
    if !x.is_null() {
        unsafe { x.write_unaligned(rd!(si_x)) };
    }
    if !y.is_null() {
        unsafe { y.write_unaligned(rd!(si_y)) };
    }
}

/// cc_set_si -- LOAD235.PAS SIRXY command: reposition the avatar (si.x/si.y)
/// and its old position, WITHOUT touching startx/starty.  Faithful to the C
/// copy: si.x:=x; si.y:=y; si.oldx:=x; si.oldy:=y.
#[no_mangle]
pub extern "C" fn cc_set_si(x: c_ushort, y: c_ushort) {
    wr!(si_x, x);
    wr!(si_y, y);
    wr!(si_oldx, x);
    wr!(si_oldy, y);
}

/// cc_set_start_pos -- LOAD235.PAS START option 3: place the avatar.  Port
/// of the engine.c copy: sets the avatar tile (si.x/si.y) + old position
/// (si.oldx/si.oldy) AND the START seed (startx/starty) that cc_game_reset()
/// re-applies.  Unlike cc_set_si(), this DOES touch startx/starty.  All six
/// are non-static externs in engine.c, so rd!/wr! touch the same storage.
#[no_mangle]
pub extern "C" fn cc_set_start_pos(x: c_ushort, y: c_ushort) {
    wr!(si_x, x);
    wr!(si_y, y);
    wr!(si_oldx, x);
    wr!(si_oldy, y);
    wr!(startx, x);
    wr!(starty, y);
}

/// cc_get_pxpy -- return the avatar feet offset (px / py, AKTIV35.PAS).
#[no_mangle]
pub extern "C" fn cc_get_pxpy(pout_px: *mut c_int, pout_py: *mut c_int) {
    if !pout_px.is_null() {
        unsafe { pout_px.write_unaligned(rd!(px) as c_int) };
    }
    if !pout_py.is_null() {
        unsafe { pout_py.write_unaligned(rd!(py) as c_int) };
    }
}

/// cc_set_poloha -- set the panak pose frame.
#[no_mangle]
pub extern "C" fn cc_set_poloha(p: u8) {
    wr!(poloha, p);
}

/// cc_get_poloha -- return the panak pose frame.
#[no_mangle]
pub extern "C" fn cc_get_poloha() -> u8 {
    rd!(poloha)
}

/// cc_set_death_color -- recycle-draw ghost colour (C: `(unsigned int)num`).
#[no_mangle]
pub extern "C" fn cc_set_death_color(num: c_int) {
    wr!(death_color, num as c_uint);
}

/// cc_clear_bitmap -- zero the back buffer (fb_vfill(0)).
#[no_mangle]
pub extern "C" fn cc_clear_bitmap() {
    unsafe { fb_vfill(0) };
}

/// cc_pp_set_key -- TEST HOOK: inject the captured DOS key word into
/// g_step_key so a step-able pouzi_predmet() sees a key arrive.
#[no_mangle]
pub extern "C" fn cc_pp_set_key(k_v: c_ushort) {
    wr!(g_step_key, k_v);
}

/// cc_zhasni_vec -- switch an object off (hide it from print_predmet2).  The
/// scene is redrawn every frame, so this only clears the object's *visible*
/// flag; the next redraw re-prints the scene.  Faithful port of the C
/// `zhasni_vec_local` (`v->visible = 0`).  Called by the inventory overlay
/// (game_menu_inventory, both the C and Rust copies) and by cc_use_vec after a
/// funk 6/7/8/10 effect.  PURE: touches only the pointed-at object, no
/// engine-internal statics -- so it splits cleanly, unlike cc_use_vec /
/// cc_draw_inventar / cc_hra_step (which drag in strata_zivota / redraw_local /
/// accomplished / draw_lifes, the unported blitters, and the arcade_step /
/// maze_step state machines).
#[no_mangle]
pub extern "C" fn cc_zhasni_vec(v: *mut TPredmet) {
    // C: `v->visible = 0;`.  All callers pass &g_vec[mov] (valid), but guard the
    // null pointer defensively -- it never changes observable behaviour.
    if !v.is_null() {
        unsafe { ptr::addr_of_mut!((*v).visible).write(0) };
    }
}

// ---------------------------------------------------------------------------
// cc_use_vec slice -- use_vec / accomplished / cc_use_vec  (LOAD235.PAS).
// Split OUT of engine.c (the "cc_use_vec" slice) and ported here.  engine_cc.c
// carries the all-C baseline copy (rust=[]); when rust=["engine_cc"] this file
// is what the C linker resolves.
//
//   * cc_use_vec(mov) -- the exported entry point menu_init() calls.  A thin
//     wrapper that forwards to the internal use_vec().
//   * use_vec(mov) -- a Y-object (c[0]=='Y') reaches here from zisti_vec().
//     The danger check runs FIRST (LOAD235.PAS:1482): a dangerous object
//     ('D', or 'S' while god_time==0) costs a life via strata_zivota() and is
//     NOT removed; non-dangerous objects run their case-funk effect below.
//   * accomplished() -- the level-complete coordinator: play the "success"
//     block, then arm the level-complete dialog (acc_init()).
//
// Faithfulness contract: every state change (g_vec[*].mie/visible, st.mie,
// g_bl, g_freez_time/g_god_time, zivoty, si_x/si_y) is byte-identical to the
// engine.c copy, so the all-C vs full-RUST PPM diff is empty.  The visual-only
// redraw_local(1) and the timer-based rewait() are true no-ops in the paced
// C-C engine, so they are omitted (identical observable behaviour).  The C
// debug fprintf logs are dropped -- they are stderr-only and do not affect the
// PPM parity oracle (matching the clean acc_init port style).
// ---------------------------------------------------------------------------

/// cc_use_vec -- run the real "use object" effect (LOAD235.PAS use_vec) for the
/// pointed-at object.  menu_init (MENU35.INC) calls this in its DIRECT-USE path:
/// when the object's name first letter is not 'W' (carryable) and not 'V'
/// ([TEXT]-dialog), the Pascal menu_init() runs use_vec(mov) immediately.
#[no_mangle]
pub extern "C" fn cc_use_vec(mov: c_ushort) {
    use_vec(mov);
}

/// use_vec -- LOAD235.PAS.  A Y-object reaches here from zisti_vec().  The
/// danger check runs FIRST (LOAD235.PAS:1482): a dangerous object ('D', or 'S'
/// while god_time==0) costs a life via strata_zivota() and is NOT picked up.
/// Non-dangerous objects run their case-funk effect below.  Faithful port of
/// the engine.c copy.
#[no_mangle]
pub extern "C" fn use_vec(mov: c_ushort) {
    // Mutable borrow of the object array for the whole function body.
    let mut gv: &mut [TPredmet; 201] = unsafe { &mut *ptr::addr_of_mut!(g_vec) };

    if mov == 0 || mov > rd!(g_nahrane_veci) {
        return;
    }

    // Danger check -- LOAD235.PAS:1482.  A Y-object whose 3rd name char
    // (c[2]) is 'D', or 'S' while not under a god effect (g_god_time==0), costs
    // a life via strata_zivota() and is NOT removed.  Guard on !g_the_koniec.
    let dangerous = (gv[mov as usize].c[2] == b'D')
        || ((gv[mov as usize].c[2] == b'S') && rd!(g_god_time) == 0);
    if dangerous && rd!(g_the_koniec) == 0 {
        unsafe {
            strata_zivota();
        };
        return;
    }

    let funk: u16 = gv[mov as usize].funk;
    match funk {
        // case 1: TELEPORT -- move the avatar to (inf1*8+8, inf2*8+8).
        1 => {
            let mv = &gv[mov as usize];
            wr!(si_x, (mv.inf1 as u32 * 8 + 8) as c_ushort);
            wr!(si_y, (mv.inf2 as u32 * 8 + 8) as c_ushort);
            wr!(si_oldx, rd!(si_x));
            wr!(si_oldy, rd!(si_y));
            // rewait() -- timer-based no-op in the paced C-C engine.
        }
        // case 6: objavenie/zmiznutie textury -- set st.mie[f][ff+1] = inf5
        // (inf5 is the new texture index; 0 = background/wall).
        6 => {
            unsafe { cc_zhasni_vec(ptr::addr_of_mut!(gv[mov as usize])) };
            let inf1 = gv[mov as usize].inf1;
            let inf3 = gv[mov as usize].inf3;
            let inf2 = gv[mov as usize].inf2;
            let inf4 = gv[mov as usize].inf4;
            let inf5 = gv[mov as usize].inf5;
            gv[mov as usize].mie = 2;
            let mut a = (inf1 as i32) / 2;
            let mut b = (inf3 as i32) / 2;
            if a > b {
                let t = a;
                a = b;
                b = t;
            }
            let c0 = (inf2 as i32) / 2;
            let c1 = (inf4 as i32) / 2;
            let nv: u8 = inf5 as u8;
            let stg: &mut TStage = unsafe { &mut *ptr::addr_of_mut!(st) };
            let rows = MIE_X + 2; // 40  (st.mie / g_bl row bound)
            let cols = MIE_Y + 1; // 27  (st.mie / g_bl col bound)
            let mut f = a;
            while f <= b {
                let mut g = c0;
                while g <= c1 {
                    // C writes st.mie[f][g+1] (note the +1 column offset).
                    if f >= 0 && f < rows as i32 && (g + 1) >= 0 && (g + 1) < cols as i32 {
                        stg.mie[f as usize][(g + 1) as usize] = nv;
                    }
                    g += 1;
                }
                f += 1;
            }
            // redraw_local(1) -- visual-only no-op.
        }
        // case 7: objavenie predmetov -- reveal objects with c[3]==inf1.
        7 => {
            unsafe { cc_zhasni_vec(ptr::addr_of_mut!(gv[mov as usize])) };
            let target = gv[mov as usize].inf1 as u8;
            gv[mov as usize].mie = 2;
            let mut f: c_ushort = 1;
            while f <= rd!(g_nahrane_veci) {
                if gv[f as usize].c[3] == target {
                    gv[f as usize].mie = rd!(g_miestnost);
                    gv[f as usize].visible = 1;
                }
                f += 1;
            }
            // redraw_local(1) -- visual-only no-op.
        }
        // case 8: zmiznu veci -- hide objects with c[3]==inf1 (mie:=2).
        8 => {
            unsafe { cc_zhasni_vec(ptr::addr_of_mut!(gv[mov as usize])) };
            let target = gv[mov as usize].inf1 as u8;
            gv[mov as usize].mie = 2;
            let mut f: c_ushort = 1;
            while f <= rd!(g_nahrane_veci) {
                if gv[f as usize].c[3] == target {
                    gv[f as usize].mie = 2;
                }
                f += 1;
            }
            // redraw_local(1) -- visual-only no-op.
        }
        // case 9: finished -- the level is won.
        9 => {
            accomplished();
        }
        // case 10: prida zivot -- add a life.
        10 => {
            unsafe { cc_zhasni_vec(ptr::addr_of_mut!(gv[mov as usize])) };
            gv[mov as usize].mie = 2;
            wr!(zivoty, rd!(zivoty) + gv[mov as usize].inf1 as c_int);
            draw_lifes();
            // redraw_local(1) -- visual-only no-op.
        }
        // case 11: prida/ubava casti bludiska -- MAP reveal/hide of the fog.
        11 => {
            if rd!(maze_bl_active) != 0 {
                unsafe { cc_zhasni_vec(ptr::addr_of_mut!(gv[mov as usize])) };
                gv[mov as usize].mie = 2;
                let m: u16 = gv[mov as usize].inf1;
                // C switch(inf1) has NO default: unknown values fall straight
                // past the four reveal/hide loops to the visible-clear below.
                match m {
                    0 => {
                        /* reveal all -> maze goes dark again */
                        let gbl: &mut [[u8; 27]; 40] = unsafe { &mut *ptr::addr_of_mut!(g_bl) };
                        let mut f = 0i32;
                        while f <= MIE_X as i32 {
                            let mut ff = 0i32;
                            while ff <= MIE_Y as i32 {
                                gbl[f as usize][ff as usize] = 0;
                                ff += 1;
                            }
                            f += 1;
                        }
                    }
                    1 => {
                        /* reveal the whole maze */
                        let gbl: &mut [[u8; 27]; 40] = unsafe { &mut *ptr::addr_of_mut!(g_bl) };
                        let mut f = 0i32;
                        while f <= MIE_X as i32 {
                            let mut ff = 0i32;
                            while ff <= MIE_Y as i32 {
                                gbl[f as usize][ff as usize] = 1;
                                ff += 1;
                            }
                            f += 1;
                        }
                    }
                    2 => {
                        /* hide a rectangular range [inf2..inf4]x[inf3..inf5] */
                        let gbl: &mut [[u8; 27]; 40] = unsafe { &mut *ptr::addr_of_mut!(g_bl) };
                        let f0 = gv[mov as usize].inf2 as i32;
                        let f1 = gv[mov as usize].inf4 as i32;
                        let c0 = gv[mov as usize].inf3 as i32;
                        let c1 = gv[mov as usize].inf5 as i32;
                        let mut f = f0;
                        while f <= f1 {
                            let mut ff = c0;
                            while ff <= c1 {
                                if f >= 0 && f <= MIE_X as i32 && ff >= 0 && ff <= MIE_Y as i32 {
                                    gbl[f as usize][ff as usize] = 0;
                                }
                                ff += 1;
                            }
                            f += 1;
                        }
                    }
                    3 => {
                        /* reveal a rectangular range */
                        let gbl: &mut [[u8; 27]; 40] = unsafe { &mut *ptr::addr_of_mut!(g_bl) };
                        let f0 = gv[mov as usize].inf2 as i32;
                        let f1 = gv[mov as usize].inf4 as i32;
                        let c0 = gv[mov as usize].inf3 as i32;
                        let c1 = gv[mov as usize].inf5 as i32;
                        let mut f = f0;
                        while f <= f1 {
                            let mut ff = c0;
                            while ff <= c1 {
                                if f >= 0 && f <= MIE_X as i32 && ff >= 0 && ff <= MIE_Y as i32 {
                                    gbl[f as usize][ff as usize] = 1;
                                }
                                ff += 1;
                            }
                            f += 1;
                        }
                    }
                    _ => {}
                }
                // Visual-only: hide every object this frame; the next
                // check_visible() re-reveals the tiles g_bl now exposes.
                let mut f: c_ushort = 1;
                while f <= rd!(g_nahrane_veci) {
                    gv[f as usize].visible = 0;
                    f += 1;
                }
            }
        }
        // case 13: zhasne jednu uroven, rozsviei druhu -- darken objects whose
        // c[3]==inf1, reveal those whose c[3]==inf2.
        13 => {
            let dh = gv[mov as usize].inf1 as u8;
            let rh = gv[mov as usize].inf2 as u8;
            let mut f: c_ushort = 1;
            while f <= rd!(g_nahrane_veci) {
                if gv[f as usize].c[3] == dh {
                    gv[f as usize].mie = 2;
                }
            }
            let mut f: c_ushort = 1;
            while f <= rd!(g_nahrane_veci) {
                if gv[f as usize].c[3] == rh {
                    gv[f as usize].mie = rd!(g_miestnost);
                }
            }
            unsafe { cc_zhasni_vec(ptr::addr_of_mut!(gv[mov as usize])) };
            gv[mov as usize].mie = 2;
            // redraw_local(1) -- visual-only no-op.
            unsafe {
                cc_reprint_predmet();
            };
        }
        // case 14: prechod do druhej miestnosti -- a funk-14 door transfers the
        // avatar to another room.
        14 => {
            unsafe {
                transfer_to_new_stage(
                    gv[mov as usize].inf1,
                    gv[mov as usize].inf2,
                    gv[mov as usize].inf3,
                    0,
                );
            };
        }
        // case 19: MRAZAK 1 ; GOD 2 ; MIX 3 -- activate a freezer / god / mix
        // effect keyed on inf2 (mirrors set_freez / set_god: timer += inf1,
        // cap 254).
        19 => {
            unsafe { cc_zhasni_vec(ptr::addr_of_mut!(gv[mov as usize])) };
            unsafe {
                pust_extra(gv[mov as usize].z1 as c_int);
            };
            let fx = gv[mov as usize].inf2;
            gv[mov as usize].mie = 2;
            if fx == 1 {
                let t = rd!(g_freez_time) as i32 + gv[mov as usize].inf1 as i32;
                wr!(g_freez_time, if t < 255 { t as u8 } else { 254 });
            } else if fx == 2 {
                let t = rd!(g_god_time) as i32 + gv[mov as usize].inf1 as i32;
                wr!(g_god_time, if t < 255 { t as u8 } else { 254 });
            } else if fx == 3 {
                let tz = rd!(g_freez_time) as i32 + gv[mov as usize].inf1 as i32;
                wr!(g_freez_time, if tz < 255 { tz as u8 } else { 254 });
                let tg = rd!(g_god_time) as i32 + gv[mov as usize].inf1 as i32;
                wr!(g_god_time, if tg < 255 { tg as u8 } else { 254 });
            }
        }
        // default -- a harmless Y-object: just switch it off.
        _ => {
            unsafe { cc_zhasni_vec(ptr::addr_of_mut!(gv[mov as usize])) };
            gv[mov as usize].mie = 2;
            // redraw_local(1) -- visual-only no-op.
        }
    }
}

/// accomplished -- SI35.PAS / LOAD235.PAS: the level-complete coordinator.  Play
/// the "success" block when the level is won, then arm the level-complete
/// dialog (acc_init()).  Faithful port of the engine.c copy.
#[no_mangle]
pub extern "C" fn accomplished() {
    let cfg = rd!(g_cfg);
    if unsafe { sound_enabled() } != 0 && cfg.snd_succes[0] != 0 {
        // DOS LOAD235.PAS: reload_sound(3, zvukovy_subor, snd_succes); pust(3).
        unsafe {
            reload_sound(
                3,
                cfg.zvukovy_subor.as_ptr() as *const c_char,
                cfg.snd_succes.as_ptr() as *const c_char,
            );
            pust(3);
        }
    }
    acc_init();
}

// ---------------------------------------------------------------------------
// Level-transition / life-loss / room coordinators -- split OUT of engine.c
// These are the primitives the
// run-loop / use_vec() call when the room changes or a life is lost:
//
//   play_ball()          -- (LOAD235.PAS) replay the in-room object sounds in
//                           the current pose.  Called by go_to_new_stage +
//                           strata_zivota.  Sound-only (no PPM effect).
//   go_to_new_stage()    -- transfer the avatar to room <mix> at cell (x,y),
//                           then play_ball() (LOAD235.PAS:287).
//   go_to_new_stage2()   -- same, WITHOUT play_ball() (the teleport-in-place
//                           variant; the pose is already the target pose).
//   transfer_to_new_stage() -- dispatch go_to_new_stage2 (tr!=0) vs
//                           go_to_new_stage (tr==0).  The Rust use_vec()
//                           funk=14 door path calls this.
//   cc_gomap()           -- switch the current room WITHOUT moving the avatar
//                           (LOAD235.PAS GOMAP, MENU35.INC:37).  Called from
//                           game_menu_inventory's GOMAP command.
//   strata_zivota()      -- LOAD235.PAS:1859 "lose a life" coordinator.  The
//                           Rust use_vec() danger-check path calls this.
//   accomplish()         -- LOAD235.PAS: reveal the '~' exit door (mie:=1,
//                           visible:=1).  Called from cc_dbg_accomplish (C)
//                           and the Rust use_vec() funk=11 path.
//
// They share three engine-internal globals that were `static` in engine.c and
// are now non-static extern so the Rust copy can read/write them:
//   aktual      -- the current map number (save_map/load_map slot)
//   def_freez_time / def_god_time -- default freeze/god timers (strata_zivota)
// ---------------------------------------------------------------------------

/// play_ball -- LOAD235.PAS.  (Re)play in-room object sounds after a level
/// load/restart (called by go_to_new_stage + strata_zivota):
///   funk-17 objects -> pust(basic_snd+inf1-1)   (basic_snd == 8)
///   funk-15 objects -> pust(6)
///   funk-18 objects -> pust_extra(z1)
/// Guarded by the master sound enable (sound_enabled()).  The freez_time /
/// c[2]<>'S' guards mirror the Pascal exactly.  Faithful to the engine.c copy.
fn play_ball() {
    if unsafe { sound_enabled() } == 0 {
        return;
    } /* sound disabled */
    let mie = rd!(g_miestnost);
    let mut gv: &mut [TPredmet; 201] = unsafe { &mut *ptr::addr_of_mut!(g_vec) };
    let n: c_ushort = rd!(g_nahrane_veci);
    let mut f: c_ushort = 1;
    while f <= n {
        let cell = &mut gv[f as usize];
        if cell.funk == 17 {
            if cell.mie == mie && cell.visible != 0 {
                cell.inf5 = 0;
                cell.inf6 = 0;
                if rd!(g_freez_time) == 0 {
                    unsafe {
                        pust(7 + cell.inf1 as c_int);
                    } /* basic_snd(8)+inf1-1 */
                } else if cell.c[2] != b'S' {
                    /* vec^[f].meno[3]<>'S' */
                    unsafe {
                        pust(7 + cell.inf1 as c_int);
                    }
                }
            }
        } else if (cell.funk == 15 || cell.funk == 18)
            && cell.mie == mie
            && cell.visible != 0
            && cell.x == cell.oox
            && cell.y == cell.ooy
        {
            if cell.funk == 15 {
                if rd!(g_freez_time) == 0 {
                    unsafe {
                        pust(6);
                    }
                } else if cell.c[2] != b'S' {
                    unsafe {
                        pust(6);
                    }
                }
            } else {
                /* funk == 18 */
                if rd!(g_freez_time) == 0 {
                    unsafe {
                        pust_extra(cell.z1 as c_int);
                    }
                } else if cell.c[2] != b'S' {
                    unsafe {
                        pust_extra(cell.z1 as c_int);
                    }
                }
            }
        }
        f += 1;
    }
}

/// go_to_new_stage2 -- LOAD235.PAS.  Transfer to room <mix> WITHOUT replaying
/// the in-room sounds (the teleport-in-place variant).  Faithful port of the
/// engine.c copy: clamp the target into si_x/si_y only when past the 8-px
/// boundary, mirror to si_oldx/oldy + startx/starty, switch the map slot, set
/// the current room index.  `aktual` / `def_*` are non-static externs.
#[no_mangle]
pub extern "C" fn go_to_new_stage2(mix: c_ushort, x: c_ushort, y: c_ushort) {
    if x > 8 {
        wr!(si_x, x);
    }
    if y > 8 {
        wr!(si_y, y);
    }
    wr!(si_oldx, rd!(si_x));
    wr!(si_oldy, rd!(si_y));
    wr!(startx, rd!(si_x));
    wr!(starty, rd!(si_y));
    unsafe {
        save_map(rd!(aktual) as u8);
    }
    unsafe {
        load_map(mix as u8);
    }
    wr!(aktual, mix);
    wr!(
        g_miestnost,
        if mix > 1 { 126u16.wrapping_add(mix) } else { 1 }
    );
}

/// go_to_new_stage -- LOAD235.PAS.  Transfer to room <mix> at cell (x,y), then
/// replay the in-room object sounds (play_ball()).  Faithful port of the
/// engine.c copy (the DBG fprintf is dropped -- stderr-only, no PPM impact).
///   si_x = (unsigned short)(x * 8);   si_y = (unsigned short)(y * 8 + 4);
/// (the u16 wrap mirrors C's `(unsigned short)` truncation exactly).
#[no_mangle]
pub extern "C" fn go_to_new_stage(mix: c_ushort, x: c_ushort, y: c_ushort) {
    unsafe {
        save_map(rd!(aktual) as u8);
    }
    unsafe {
        load_map(mix as u8);
    }
    wr!(si_x, x.wrapping_mul(8));
    wr!(si_y, y.wrapping_mul(8).wrapping_add(4));
    wr!(si_oldx, rd!(si_x));
    wr!(si_oldy, rd!(si_y));
    wr!(startx, rd!(si_x));
    wr!(starty, rd!(si_y));
    wr!(aktual, mix);
    wr!(
        g_miestnost,
        if mix > 1 { 126u16.wrapping_add(mix) } else { 1 }
    );
    play_ball(); /* LOAD235.PAS:287 -- re-play in-room sfx */
}

/// transfer_to_new_stage -- the room-transition dispatcher.  tr!=0 -> the
/// teleport-in-place go_to_new_stage2(); tr==0 -> go_to_new_stage() (with the
/// in-room-sound replay).  Faithful port of the engine.c body.
#[no_mangle]
pub extern "C" fn transfer_to_new_stage(mix: c_ushort, x: c_ushort, y: c_ushort, tr: c_int) {
    if tr != 0 {
        go_to_new_stage2(mix, x, y);
    } else {
        go_to_new_stage(mix, x, y);
    }
}

/* cc_gomap -- LOAD235.PAS GOMAP command (MENU35.INC:37): switch the current
room WITHOUT moving the avatar.  Faithful port:
    save_map(aktual); load_map(a);
    aktual = a;
    if a>1 then miestnost:=a+126 elseiestnost:=1;
We record the new map in `aktual` (mirroring go_to_new_stage) so the next
save_map() writes the correct slot, and set g_miestnost so
cc_print_predmet2() blits the NEW room's objects (filtered by mie==miestnost)
instead of the previous room's.  Called from game_menu_inventory's GOMAP. */
#[no_mangle]
pub extern "C" fn cc_gomap(a: u8) {
    unsafe {
        save_map(rd!(aktual) as u8);
    }
    unsafe {
        load_map(a);
    }
    wr!(aktual, a as u16);
    wr!(
        g_miestnost,
        if a > 1 {
            126u16.wrapping_add(a as u16)
        } else {
            1
        }
    );
}

/// accomplish -- SI35.PAS / LOAD235.PAS: reveal the '~' exit door.
///
/// Pascal:
///   for f:=1 to nahrane_veci do
///     if vec^[f].meno[4]='~' then begin vec^[f].mie:=1; zobraz_vec(vec^[f]); end;
///
/// The exit door is loaded in a *different* layer (mie = ord('~') == 126), so
/// it is neither drawn nor detected until the level is won.  accomplish()
/// drops it into the current room (mie:=1) and sets visible=1 (exactly as the
/// Pascal zobraz_vec() blit did) so the revealed door is shown AND becomes the
/// pickable/collidable trigger (funk=9 -> accomplished()) the player walks
/// into.  Faithful port of the engine.c copy: the DOS "acces" sound (guarded
/// by sound_enabled() + the configured block) is the only side effect; the
/// DBG fprintf is dropped (stderr-only, no PPM impact).
#[no_mangle]
pub extern "C" fn accomplish() {
    let cfg = rd!(g_cfg);
    if cfg.snd_acces[0] != 0 && unsafe { sound_enabled() } != 0 {
        // DOS LOAD235.PAS: reload_sound(3, zvukovy_subor, snd_acces); pust(3).
        unsafe {
            reload_sound(
                3,
                cfg.zvukovy_subor.as_ptr() as *const c_char,
                cfg.snd_acces.as_ptr() as *const c_char,
            );
            pust(3);
        }
    }
    let n: c_ushort = rd!(g_nahrane_veci);
    let mut gv: &mut [TPredmet; 201] = unsafe { &mut *ptr::addr_of_mut!(g_vec) };
    let mut f: c_int = 1;
    while f <= n as c_int {
        let cell = &mut gv[f as usize];
        if cell.c[3] == b'~' {
            cell.mie = 1;
            cell.visible = 1;
        }
        f += 1;
    }
}

/// strata_zivota -- LOAD235.PAS:1859.  Lose a life.  Faithful to the Pascal:
///   1. non_key -- clear the physical-key table
///   2. reset the god / freeze effect timers to their defaults (def_*)
///   3. set_old_pos -- snap every in-room 'S' object back to its home cell
///      (oox/ooy) so the level restarts clean
///   4a. zivoty == 0 : game over (the_koniec + restart).  The R.I.P. splash
///       is painted by the run-loop state-20 dialog, so here we only arm the
///       flags and let the frozen scene persist until the player acks it.
///   4b. else        : dec(zivoty), respawn the avatar at START, reset rollup,
///       restart the pose (play_ball + init_charakter).
/// The palette fade, sounds (unfreeze/ungod/strata) and rewait are visual/audio
/// only and the scene is redrawn every frame, so they are no-ops here.  The
/// DBG fprintf is dropped (stderr-only, no PPM impact).  Faithful port of the
/// engine.c copy.  The Rust use_vec() danger-check path calls this.
#[no_mangle]
pub extern "C" fn strata_zivota() {
    unsafe {
        non_key();
    };
    // freez_time := def_freez_time;  god_time := def_god_time;
    wr!(g_freez_time, rd!(def_freez_time));
    wr!(g_god_time, rd!(def_god_time));

    // set_old_pos -- LOAD235.PAS:1547.  Reset every in-room 'S' object to its
    // original home cell so monsters return to their start on life loss.
    let mie = rd!(g_miestnost);
    let n: c_ushort = rd!(g_nahrane_veci);
    let mut gv: &mut [TPredmet; 201] = unsafe { &mut *ptr::addr_of_mut!(g_vec) };
    let mut f: c_ushort = 1;
    while f <= n {
        let cell = &mut gv[f as usize];
        if cell.mie == mie && cell.c[2] == b'S' {
            cell.x = cell.oox;
            cell.y = cell.ooy;
            cell.ox = cell.oox;
            cell.oy = cell.ooy;
        }
        f += 1;
    }

    if rd!(zivoty) == 0 {
        // LOAD235.PAS: game over -- arm the flags, play the "koniec" block.
        wr!(g_the_koniec, 1);
        wr!(g_restart, 1);
        let cfg = rd!(g_cfg);
        unsafe {
            reload_sound(
                3,
                cfg.zvukovy_subor.as_ptr() as *const c_char,
                cfg.snd_koniec.as_ptr() as *const c_char,
            );
            pust(3);
        }
    } else {
        // LOAD235.PAS: lose a life -- play the "strata" block.
        let cfg = rd!(g_cfg);
        unsafe {
            reload_sound(
                3,
                cfg.zvukovy_subor.as_ptr() as *const c_char,
                cfg.snd_strata.as_ptr() as *const c_char,
            );
            pust2(3);
        }
        wr!(zivoty, rd!(zivoty) - 1);
        wr!(si_x, rd!(startx));
        wr!(si_y, rd!(starty));
        wr!(si_oldx, rd!(si_x));
        wr!(si_oldy, rd!(si_y));
        wr!(rollup, 0);
        // redraw_local(1) -- visual-only no-op (scene redrawn next frame).
        // play_ball + init_charakter -- restart the pose (drawn next step).
        play_ball();
        unsafe {
            init_charakter(
                rd!(resx),
                rd!(resy),
                rd!(si_x) as c_uint + rd!(px) as c_uint,
                rd!(si_y) as c_uint + rd!(py) as c_uint,
                rd!(poloha) as c_uint,
                rd!(si_buf) as c_uint,
                unsafe { cc_ar() },
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Rendering-core accessors -- the 3 *entangled* accessors split OUT of
// engine.c. They call the SHARED rendering core that engine.c now
// exposes as non-static externs (cc_rectangle2 / putseg2 / putseg2_ar /
// cc_ar / fb_vstr_nobg).  The C copies live in engine_cc.c (all-C baseline);
// these Rust copies compile when rust=["engine_cc"].
// ---------------------------------------------------------------------------

// HUD_VYPISY -- the top row of the bottom HUD bar (engine.c).
const HUD_VYPISY: c_int = 460;

// ANIM_NUMS -- number of animation cells in the anim sheet (engine.c).  The
// anim table is ANIM_NUMS*256 bytes; cc_print_predmet2 reads it via `anim`.
pub const ANIM_NUMS: usize = 80;

// TX(ja,n) == g_tx[(ja)-1][(n)-1]  (siriel.h).  Returns a 'static pointer to
// the 21-byte translated cell.  g_tx is a plain `static`, so the borrow is
// 'static and no unsafe is needed beyond taking the pointer.
fn tx_ptr(ja: u8, n: u8) -> *const c_char {
    unsafe { &g_tx[(ja - 1) as usize][(n - 1) as usize] }.as_ptr() as *const c_char
}

// TX2(ja,n) == g_tx2[(ja)-1][(n)-1]  (siriel.h).  Second translation table
// (the "WOW !" / "Password" second line) used by acc_paint.
fn tx2_ptr(ja: u8, n: u8) -> *const c_char {
    unsafe { &g_tx2[(ja - 1) as usize][(n - 1) as usize] }.as_ptr() as *const c_char
}

/// draw_inventar -- "Inventory:" + up to 3 held items.  Faithful port of the
/// engine.c body (now the C copy lives in engine_cc.c for the all-C baseline):
/// an empty slot shows cell 45 of the character sheet, an occupied slot shows
/// vec^[own[f]].obr from the GVECI table (g_handle4).  Also exported (the C
/// draw_hud() in engine.c calls it directly each frame).  Faithful to C: the
/// slot bound `slot > g_nahrane_veci` is a signed compare against (int) the
/// unsigned-short count, exactly as C promotes it.
#[no_mangle]
pub extern "C" fn draw_inventar() {
    // cc_rectangle2(115, HUD_VYPISY-9, 3*35, resy, 0) -- clear the 3 cells
    unsafe {
        cc_rectangle2(
            115,
            (HUD_VYPISY - 9) as c_int,
            3 * 35,
            rd!(resy) as c_int,
            0,
        );
    }

    // fb_vstr_nobg(40, HUD_VYPISY-9, TX(g_ja,27), 15) -- "Inventory:"
    unsafe {
        fb_vstr_nobg(40, (HUD_VYPISY - 9) as c_int, tx_ptr(rd!(g_ja), 27), 15);
    }

    let mut f: c_int = 1;
    while f <= 3 {
        let slot: c_int = rd!(own)[f as usize] as c_int;
        if slot <= 0 || slot > (rd!(g_nahrane_veci) as c_int) {
            // empty slot -> cell 45 of the character sheet
            unsafe {
                putseg2(
                    (80 + f * 35) as c_uint,
                    (HUD_VYPISY - 9) as c_uint,
                    rd!(resx),
                    rd!(resy),
                    45,
                    13,
                    cc_ar(),
                );
            }
        } else {
            // occupied slot -> vec^[own[f]].obr from the GVECI table
            let gv: &[TPredmet; 201] = unsafe { &*ptr::addr_of!(g_vec) };
            unsafe {
                putseg2_ar(
                    (80 + f * 35) as c_uint,
                    (HUD_VYPISY - 9) as c_uint,
                    rd!(resx),
                    rd!(resy),
                    gv[slot as usize].obr as c_uint,
                    13,
                    ptr::addr_of!(g_handle4[0]) as *mut u8,
                );
            }
        }
        f += 1;
    }
}

/// cc_draw_inventar -- entry point the menu overlay calls to repaint the HUD
/// inventory bar.  Port of the engine.c wrapper.
#[no_mangle]
pub extern "C" fn cc_draw_inventar() {
    draw_inventar();
}

/// cc_put_obj_sprite(x,y,obr,col) -- blit an object's sprite from the
/// g_handle4 object table (putseg2_ar with transparent colour col).  Port of
/// the engine.c wrapper.
#[no_mangle]
pub extern "C" fn cc_put_obj_sprite(x: c_uint, y: c_uint, obr: c_ushort, col: u8) {
    unsafe {
        putseg2_ar(
            x,
            y,
            rd!(resx),
            rd!(resy),
            obr as c_uint,
            col as c_uint,
            ptr::addr_of!(g_handle4[0]) as *mut u8,
        );
    }
}

/// cc_put_char_cell(x,y,cell,col) -- blit one cell of the character sheet
/// (putseg2(...,ar^)).  Port of the engine.c wrapper.
#[no_mangle]
pub extern "C" fn cc_put_char_cell(x: c_uint, y: c_uint, cell: u8, col: u8) {
    unsafe {
        putseg2(
            x,
            y,
            rd!(resx),
            rd!(resy),
            cell as c_uint,
            col as c_uint,
            cc_ar(),
        );
    }
}

// ---------------------------------------------------------------------------
// Per-frame object blitter -- split OUT of engine.c. cc_print_
// predmet2 blits every active object in the current room from the handle[4]
// (GVECI) sprite table.  The C copy lives in engine_cc.c (the all-C baseline);
// the Rust copy below compiles when rust=["engine_cc"].  Both are extern in
// engine.c so draw_state() / cc_reprint_predmet() call the one the build
// provides.
// ---------------------------------------------------------------------------

/// cc_print_predmet2 -- port of LOAD235.PAS print_predmet2.  Blits every active
/// object in the current room (`vec.mie==miestnost && visible`) from the
/// g_handle4 (GVECI) sprite table, skipping transparent colour 13.  Objects
/// whose name has 'A' in the 2nd char animate from the anim sheet
/// (`anic + anx[obr]` when `useanim`, else `bloing + anx[obr]`); an object
/// animating from bloing (`!useanim`) is mirrored (`putseg2_rev`) when heading
/// right (`smer`) -- mirrors PROCESS.PAS `process_all`.
///
/// Called every gameplay frame by draw_state() (and by cc_reprint_predmet()).
/// The DBG_* verification `fprintf` in the C copy only logs to stderr (it never
/// touches the framebuffer), so it is dropped here -- the PPM parity oracle is
/// unaffected.  The `ox/oy` "follow x/y on move" bookkeeping IS preserved (a
/// state write the gameplay code may read on a later frame).
#[no_mangle]
pub extern "C" fn cc_print_predmet2() {
    let resx_v = rd!(resx);
    let resy_v = rd!(resy);
    let nahn = rd!(g_nahrane_veci);
    let room = rd!(g_miestnost);
    let anic_v = rd!(anic) as c_uint;
    let bloing_v = rd!(bloing) as c_uint;
    let g_handle4_ptr = unsafe { ptr::addr_of!(g_handle4[0]) as *mut u8 };
    let anim_ptr = unsafe { ptr::addr_of!(anim[0]) as *mut u8 };
    // Base pointer for ox/oy writes into g_vec[wq] (a valid in-range index).
    let gv_base: *mut TPredmet = unsafe { ptr::addr_of_mut!(g_vec[0]) };
    // Immutable borrow of the constant anim-frame table (anx[fm]=fm*4).
    let anx_v: &[c_ushort; 256] = unsafe { &*ptr::addr_of!(anx) };

    let mut wq: c_ushort = 1;
    while wq <= nahn {
        // Copy out the fields this iteration needs.  We may also WRITE
        // g_vec[wq].ox/.oy below, so we read into locals rather than holding a
        // borrow across the write (mirrors C's pointer `v = &g_vec[wq]`).
        let slot: *mut TPredmet = unsafe { gv_base.add(wq as usize) };
        let v: &TPredmet = unsafe { &*slot };

        let mie = v.mie;
        let visible = v.visible;
        if mie != room || visible == 0 {
            wq += 1;
            continue;
        }
        let c1 = v.c[1];
        let useanim = v.useanim;
        let smer = v.smer;
        let change = v.change;
        let obr = v.obr;
        let x = v.x;
        let y = v.y;

        if c1 == b'A' {
            // cell = anic/anx or bloing/anx (unsigned-int arithmetic, as C).
            let base = if useanim != 0 { anic_v } else { bloing_v };
            let cell: c_uint = (base + anx_v[obr as usize] as c_uint) as c_uint;
            if change != 0 {
                // process_all: on move, ox/oy follow x/y (the old cell is gone
                // with the fresh per-frame redraw).
                unsafe {
                    ptr::addr_of_mut!((*slot).ox).write(x);
                    ptr::addr_of_mut!((*slot).oy).write(y);
                }
            }
            // PROCESS.PAS process_all mirror: an object animating from bloing
            // (!useanim) is drawn mirrored (putseg2_rev) when heading right.
            if useanim == 0 && smer != 0 {
                unsafe {
                    putseg2_rev(x as c_uint, y as c_uint, resx_v, resy_v, cell, 13, anim_ptr);
                }
            } else {
                unsafe {
                    putseg2(x as c_uint, y as c_uint, resx_v, resy_v, cell, 13, anim_ptr);
                }
            }
        } else {
            unsafe {
                putseg2_ar(
                    x as c_uint,
                    y as c_uint,
                    resx_v,
                    resy_v,
                    obr as c_uint,
                    13,
                    g_handle4_ptr,
                );
            }
        }
        wq += 1;
    }
}

/// cc_reprint_predmet -- port of engine.c. Thin wrapper: reprint a
/// single object after its state changed.  In the C-C engine the whole scene is
/// redrawn each frame, so this forces a fresh `cc_print_predmet2()` so the
/// change is visible immediately.  `extern` decls live in engine.c +
/// game_menu_inventory.rs; the Rust `#[no_mangle]` copy below is the one the
/// Rust callers (draw_state / the use_vec branch in engine_cc.rs, the inventory
/// overlay in game_menu_inventory.rs) link.
#[no_mangle]
pub extern "C" fn cc_reprint_predmet() {
    cc_print_predmet2();
}

// ---------------------------------------------------------------------------
// HUD BAR (LOAD235.PAS redraw) -- the bottom bar: timer + score + lives +
// inventory. Split OUT of engine.c (HUD slice) so the whole bar is
// one portable module.  These mirror the C copies in engine_cc.c exactly; the
// all-C baseline links engine_cc.c, the rust=["engine_cc"] build links these
// #[no_mangle] exports.  They call the shared rendering core + sound helpers
// (all `extern` above) and mutate the exposed HUD state (score/basic_score/
// zivoty/g_draw_timer_calls).  HUD_VYPISY + tx_ptr() are defined above.
// ---------------------------------------------------------------------------

// TX(ja,n) -> the n-th translation glyph (a 21-byte C-string slot) for the
// current language.  Mirrors the C macro TX(ja,n)=g_tx[ja-1][n-1]; read through
// tx_ptr() (a pointer into the g_tx static) inside hud_buf().
//
// Build a null-terminated buffer "<glyph><num>" exactly like C snprintf("%s%d").
fn hud_buf(n: c_uint, num: c_int) -> [u8; 48] {
    let p = tx_ptr(rd!(g_ja), n as u8);
    let glyph = unsafe { core::ffi::CStr::from_ptr(p) }.to_bytes();
    let mut buf = [0u8; 48];
    let s = format!("{}{}", core::str::from_utf8(glyph).unwrap_or(""), num);
    let bytes = s.as_bytes();
    let kk = bytes.len().min(buf.len() - 1);
    buf[..kk].copy_from_slice(&bytes[..kk]);
    buf[kk] = 0;
    buf
}

// Build a null-terminated buffer "<num>" exactly like C sprintf("%d").
fn num_buf(num: c_int) -> [u8; 16] {
    let mut buf = [0u8; 16];
    let s = format!("{}", num);
    let bytes = s.as_bytes();
    let kk = bytes.len().min(buf.len() - 1);
    buf[..kk].copy_from_slice(&bytes[..kk]);
    buf[kk] = 0;
    buf
}

/// draw_timer -- LOAD235.PAS time_out countdown label.  "Time: <timer>" at
/// (40, vypisy-26); colour 12 when low (<30s) else 15.  Counts its calls in
/// g_draw_timer_calls (read back by cc_dbg_draw_timer_calls()).
#[no_mangle]
pub extern "C" fn draw_timer() {
    wr!(g_draw_timer_calls, rd!(g_draw_timer_calls) + 1);
    let timer = rd!(g_cfg).timer;
    if timer == 0 {
        return;
    } /* no time limit set for this level */
    let c: u8 = if timer < 30 { 12 } else { 15 };
    let buf = hud_buf(1, timer as c_int);
    unsafe {
        cc_rectangle2(70, HUD_VYPISY - 26, 50, 16, 0);
    } /* time_out: clear */
    unsafe {
        fb_vstr_nobg(40, HUD_VYPISY - 26, buf.as_ptr() as *const c_char, c);
    }
}

/// redraw_score -- LOAD235.PAS.  "Score: <basic_score>" at (450, vypisy-26).
#[no_mangle]
pub extern "C" fn redraw_score() {
    let buf = hud_buf(21, rd!(basic_score));
    unsafe {
        fb_vstr_nobg(450, HUD_VYPISY - 26, buf.as_ptr() as *const c_char, 62);
    }
}

/// vypis_skore -- LOAD235.PAS.  Animate basic_score toward score, then redraw
/// the score cell so the bar counts up to the new total.  The count-up (and
/// the credit sound) only fires while sound 0 is NOT already playing.
#[no_mangle]
pub extern "C" fn vypis_skore() {
    let score_v = rd!(score);
    let basic_v = rd!(basic_score);
    if basic_v == score_v {
        return;
    }
    if unsafe { soundplaying(0) } != 0 {
        return;
    } /* credit sound still going */
    let rozdiel = (score_v - basic_v) / 5; /* div 5 -- the count-up speed */
    let rozdiel = if rozdiel == 0 { 1 } else { rozdiel };
    wr!(basic_score, rd!(basic_score) + rozdiel);
    let buf = num_buf(rd!(basic_score));
    unsafe {
        cc_rectangle2(498, HUD_VYPISY - 26, 64, 16, 0);
    } /* okno(...) clear */
    unsafe {
        pust(0);
    } /* SNDCREDIT -- re-enabled */
    unsafe {
        fb_vstr_nobg(498, HUD_VYPISY - 26, buf.as_ptr() as *const c_char, 69);
    }
}

/// draw_lifes -- LOAD235.PAS.  "Lifes: <zivoty>" + one life icon each.
#[no_mangle]
pub extern "C" fn draw_lifes() {
    let buf = hud_buf(8, rd!(zivoty));
    unsafe {
        cc_rectangle2(450, HUD_VYPISY - 9, 120, 16, 0);
    } /* clear the row */
    unsafe {
        fb_vstr_nobg(450, HUD_VYPISY - 9, buf.as_ptr() as *const c_char, 63);
    }
    let zn: c_int = if rd!(zivoty) < 5 { rd!(zivoty) } else { 5 };
    let mut f: c_int = 1;
    while f <= zn {
        unsafe {
            putseg2(
                (508 + f * 16) as c_uint,
                (HUD_VYPISY - 9) as c_uint,
                rd!(resx),
                rd!(resy),
                (f - 1) as c_uint,
                13,
                cc_ar(),
            );
        }
        f += 1;
    }
}

/// draw_hud -- paint the whole bottom bar once per gameplay frame.  Mirrors the
/// tail of LOAD235.PAS redraw(): draw_timer + redraw_score + vypis_skore
/// (score), draw_lifes (lives) and draw_inventar (inventory).
#[no_mangle]
pub extern "C" fn draw_hud() {
    draw_timer();
    redraw_score();
    vypis_skore();
    draw_lifes();
    unsafe {
        draw_inventar();
    }
}

// ---------------------------------------------------------------------------
// cc_acc dialog family -- the level-complete (state 22) and game-over
// (state 20) dialogs.  Split OUT of engine.c (the "cc_acc" slice) and ported
// here.  engine_cc.c carries the all-C baseline copy (rust=[]); when
// rust=["engine_cc"] this file is what the C linker resolves.
//
// Faithfulness contract:
//   * acc_init arms the coordinator (g_the_koniec / acc_init_flag), decides
//     acc_last and computes the next-level PASSWORD (acc_pass) by loading the
//     next level's block and reading its [MENO] field -- byte-identical to the
//     engine.c copy (same load_level_block / level_field / out_string call
//     chain, same strncpy + left-shift).
//   * acc_paint / game_over_paint draw the dialog box (cc_draw_menu_frame) +
//     the two tprint_draw labels, exactly as the C copy.
//   * acc_step / game_over_step consume one key per step and set the done flag.
//   * cc_end_state returns 22 (win) vs 20 (over).
// ---------------------------------------------------------------------------

// MAXLEN_LEVEL -- the DAT level-block buffer size (siriel.h).
const MAXLEN_LEVEL: usize = 32767;

// Literal labels blitted by the dialog painters (C string literals).
const QMARK: [c_char; 2] = [b'?' as c_char, 0];
const RIP: [c_char; 9] = [
    b'R' as c_char,
    b'.' as c_char,
    b' ' as c_char,
    b'I' as c_char,
    b'.' as c_char,
    b' ' as c_char,
    b'P' as c_char,
    b'.' as c_char,
    0,
];

// t_level / t_levels -- the Siriel level table (siriel.h).  acc_init() reads
// g_levely->lev[g_old_level+1].subor and g_levely->pocet, so the layout must
// match the C struct byte-for-byte (hence #[repr(C)]).
//   typedef struct { char meno[30]; char subor[12]; } t_level;     (42 bytes)
//   typedef struct { unsigned short pocet; t_level lev[19]; } t_levels; (800)
#[repr(C)]
#[derive(Copy, Clone)]
struct t_level {
    meno: [c_char; 30],
    subor: [c_char; 12],
}
#[repr(C)]
#[derive(Copy, Clone)]
struct t_levels {
    pocet: c_ushort,
    lev: [t_level; 19],
}

// strncpy_c -- mirror C strncpy(dst, src, n): copy up to n bytes, NUL-padding
// the tail.  Rust has no C library strncpy, so the acc port re-implements it.
unsafe fn strncpy_c(dst: *mut c_char, src: *const c_char, n: c_int) {
    let mut i: c_int = 0;
    while i < n {
        let c = *src.add(i as usize);
        dst.add(i as usize).write(c);
        if c == 0 {
            break;
        }
        i += 1;
    }
    while i < n {
        dst.add(i as usize).write(0 as c_char);
        i += 1;
    }
}

/// acc_init -- LOAD235.PAS.  Arm the level-complete coordinator, decide
/// acc_last (was this the last level?) and compute the next-level PASSWORD
/// (acc_pass).  Faithful port of the engine.c copy.
#[no_mangle]
pub extern "C" fn acc_init() {
    wr!(g_the_koniec, 1);
    wr!(acc_init_flag, 1);
    wr!(acc_done_flag, 0);
    wr!(acc_painted, 0);

    // acc_last = (g_levely && g_old_level >= g_levely->pocet) ? 1 : 0;
    let gly = rd!(g_levely);
    let acc_last_v: c_int = if !gly.is_null() {
        let levels = unsafe { &*gly };
        let ol = rd!(g_old_level) as u16;
        if ol >= levels.pocet {
            1
        } else {
            0
        }
    } else {
        0
    };
    wr!(acc_last, acc_last_v);

    // acc_pass[0] = '\0';
    unsafe {
        ptr::addr_of_mut!(acc_pass[0]).write(0 as c_char);
    }

    if rd!(acc_last) == 0 && !gly.is_null() && !rd!(g_level_dat).is_null() {
        let levels = unsafe { &*gly };
        let ol = rd!(g_old_level) as u16;
        // const char *sub = g_levely->lev[g_old_level + 1].subor;
        // (subor is NUL-terminated, so the copy below bounds the read.)
        // idx < 19 guards the [t_level;19] array (C reads lev[ol+1] unconditionally,
        // but this code only runs while acc_last==0, i.e. ol+pocet<19 in practice).
        let sub: Option<[c_char; 12]> = {
            let idx = (ol + 1) as usize;
            if idx < 19 {
                Some(levels.lev[idx].subor)
            } else {
                None
            }
        };
        // if (sub && (g_old_level + 1) <= g_levely->pocet &&
        //     load_level_block(...) > 0 &&
        //     level_field(...) && meno[0] == '>')
        if let Some(subor) = sub {
            if (ol + 1) <= levels.pocet {
                let mut subbuf: [c_char; 12] = subor; /* NUL-terminated copy */
                let mut buf: Vec<u8> = vec![0u8; MAXLEN_LEVEL + 1];
                let mut meno: [c_char; 80] = [0 as c_char; 80];
                let n = unsafe {
                    load_level_block(
                        rd!(g_level_dat),
                        (&subbuf[0] as *const c_char),
                        buf.as_mut_ptr() as *mut u8,
                        buf.len() as c_int,
                    )
                };
                if n > 0 {
                    let field_meno: [c_char; 5] = [
                        b'M' as c_char,
                        b'E' as c_char,
                        b'N' as c_char,
                        b'O' as c_char,
                        0,
                    ];
                    let found = unsafe {
                        level_field(
                            buf.as_ptr() as *const u8,
                            field_meno.as_ptr(),
                            ptr::addr_of_mut!(meno[0]),
                            80 as c_int,
                        )
                    };
                    if found != 0 && unsafe { *ptr::addr_of!(meno[0]) } == (b'>' as c_char) {
                        // strncpy(acc_pass, meno, sizeof(acc_pass)-1);
                        unsafe {
                            let ap: *mut c_char = &mut acc_pass[0] as *mut c_char;
                            strncpy_c(ap, ptr::addr_of!(meno[0]), 63);
                            ptr::addr_of_mut!(acc_pass[63]).write(0 as c_char);
                            // out_string(acc_pass, sizeof(acc_pass)); -- strip '>'
                            out_string(ap, 64 as c_int);
                        }
                    }
                }
            }
        }
    }
}

/// acc_paint -- the level-complete congratulations / password window.  Called
/// once when state 22 is entered.  Faithful port of the engine.c copy.
#[no_mangle]
pub extern "C" fn acc_paint() {
    if rd!(acc_last) != 0 {
        // last level: terminal ending
        unsafe {
            cc_draw_menu_frame(250, 190, 7, 2);
        }
        unsafe {
            tprint_draw(tx_ptr(rd!(g_ja), 4), 0, 200, 15, 2, 2, 0, 1, 1);
        }
        unsafe {
            tprint_draw(tx2_ptr(rd!(g_ja), 1), 0, 218, 15, 2, 2, 0, 1, 0);
        }
    } else {
        // next level: show the next-level PASSWORD (acc_pass, '>' stripped)
        unsafe {
            cc_draw_menu_frame(265, 190, 5, 2);
        }
        unsafe {
            tprint_draw(tx_ptr(rd!(g_ja), 3), 0, 200, 15, 2, 2, 0, 1, 1);
        }
        // acc_pass is a static mut, so reading it + taking its address is unsafe.
        let s = unsafe {
            let p = *ptr::addr_of!(acc_pass[0]);
            if p != 0 {
                ptr::addr_of!(acc_pass[0])
            } else {
                QMARK.as_ptr()
            }
        };
        unsafe {
            tprint_draw(s, 0, 218, 15, 2, 2, 0, 1, 0);
        }
    }
}

/// game_over_paint -- the R.I.P. splash.  Painted once when state 20 is entered.
#[no_mangle]
pub extern "C" fn game_over_paint() {
    unsafe {
        cc_draw_menu_frame(250, 190, 7, 2);
    }
    unsafe {
        tprint_draw(tx_ptr(rd!(g_ja), 5), 0, 200, 15, 2, 2, 0, 1, 1);
    }
    unsafe {
        tprint_draw(RIP.as_ptr(), 0, 218, 15, 2, 2, 0, 1, 0);
    }
}

/// game_over_step -- non-blocking Enter/Space/ESC wait for state 20.
#[no_mangle]
pub extern "C" fn game_over_step() {
    if rd!(g_game_over_done) != 0 {
        return;
    }
    let kk: c_ushort = rd!(g_step_key);
    if kk != 0 {
        wr!(g_step_key, 0);
        if kk == 0x1c0d || kk == 0x3920 || kk == 0x011b {
            wr!(g_game_over_done, 1);
        }
    }
}

/// cc_end_state -- decide the run-loop state after a level ends: 22 (win) or
/// 20 (game over).  Faithful port.
#[no_mangle]
pub extern "C" fn cc_end_state() -> c_int {
    if unsafe { cc_acc_init_flag() } != 0 {
        22
    } else {
        20
    }
}

/// acc_step -- non-blocking Enter/Space/ESC wait for state 22.
#[no_mangle]
pub extern "C" fn acc_step() {
    if rd!(acc_done_flag) != 0 {
        return;
    }
    let kk: c_ushort = rd!(g_step_key);
    if kk != 0 {
        wr!(g_step_key, 0);
        if kk == 0x1c0d || kk == 0x3920 || kk == 0x011b {
            wr!(acc_done_flag, 1);
        }
    }
}

// ---------------------------------------------------------------------------
// HRA_STEP SLICE -- the panak / object-movement / input / maze-arcade core.
// Split OUT of engine.c (the "hra_step" slice) and ported here.  engine_cc.c
// carries the all-C baseline copy (rust=[]); when rust=["engine_cc"] this file
// is what the C linker resolves.
//
//   cc_random          -- port of Pascal random(n) (Borland LCG, see engine.c).
//   sipka_limit        -- set the avatar step bounds (GEO.PAS).
//   non_key / key_swap / zmack -- physical-key table (klx[]) helpers.
//   sipka_fake / sipka_spat -- step + clamp / reverse (GEO.PAS).
//   keypressed / ckey / get_keyboard -- the pending DOS-key queue.
//   pl                 -- advance the panak pose-frame index.
//   po / po3           -- cell-block test (POCHECK3.INC); po3 word-wraps args.
//   time_out           -- the per-level life-timer countdown.
//   sipka_fake2 / sipka_fakex / incsx / gravitacia -- object stepping.
//   smeruj / zmen_obrazok -- SI35.PAS helpers (dead code, kept for parity).
//   movement / object_movement / panak -- the per-frame movement core.
//   export_texture / aktivuj_texturu -- maze fog reveal (LOAD235.PAS).
//   padak_init / padak / padak_done / padak_check -- the parachute sprite.
//   help_in_game / maze_step / arcade_step / hra_step_local -- cc_hra_step.
//   zisti_vec          -- discover + act on the pointed-at object.
//
// Faithfulness contract: every state write (si_x/si_y, poloha, g_vec[*],
// rollup/rolldown/same/pom/pad_pol, anim_count/anic/bloing, step_count,
// g_shut_down_siriel, ok, pending flags) is byte-identical to engine.c, so the
// all-C vs full-RUST PPM diff is empty over the 1201-frame oracle.  Integer
// arithmetic mirrors C's int-promotion and u16 wraparound exactly.  The C
// debug fprintf logs are dropped -- stderr-only, no PPM impact.
// ---------------------------------------------------------------------------

// cc_random -- file-local LCG seed (engine.c: `static unsigned int cc_rand_seed`).
static mut CC_RAND_SEED: c_uint = 1;
// time_out -- file-local tick counter.
static mut TIME_OUT_TICKS: c_long = 0;

// CC_INC1 / CC_DEC1 -- `p = (unsigned short)((int)p +/- 1)` (u16 wraparound).
#[allow(dead_code)]
fn cc_inc1(p: &mut u16) {
    *p = ((*p as i16) + 1) as u16;
}
#[allow(dead_code)]
fn cc_dec1(p: &mut u16) {
    *p = ((*p as i16) - 1) as u16;
}
// CC_ADDW / CC_SUBW -- (unsigned short)((int)a +/- (int)b).
#[allow(dead_code)]
fn cc_addw(a: u16, b: u16) -> u16 {
    ((a as i32) + (b as i32)) as u16
}
#[allow(dead_code)]
fn cc_subw(a: u16, b: u16) -> u16 {
    ((a as i32) - (b as i32)) as u16
}

/// cc_random -- port of Pascal random(n): Borland LCG
/// seed := (seed * 22695477) & 0xFFFFFF ; random(n) = (seed * n) / 16777216.
/// Faithful to the engine.c copy.
#[allow(dead_code)]
fn cc_random(n: u16) -> u16 {
    if n == 0 {
        return 0;
    }
    unsafe {
        let seed = ptr::addr_of_mut!(CC_RAND_SEED);
        let s = seed.read();
        let s2 = ((s as u64) * 22695477u64) & 0xFFFFFFu64;
        seed.write(s2 as u32);
        ((s2 as u32 * n as u32) / 16777216u32) as u16
    }
}

/// sipka_limit -- GEO.PAS: set the avatar step bounds + joystick flags.
#[no_mangle]
pub extern "C" fn sipka_limit(
    sminx: c_ushort,
    sminy: c_ushort,
    smaxx: c_ushort,
    smaxy: c_ushort,
    sstep: c_ushort,
    abile: c_int,
    tol: u8,
    h: c_int,
    d: c_int,
    l: c_int,
    p: c_int,
) {
    wr!(sipkaminx, sminx);
    wr!(sipkaminy, sminy);
    wr!(sipkamaxx, smaxx);
    wr!(sipkamaxy, smaxy);
    wr!(sipkastep, sstep);
    wr!(joystick_able, abile);
    wr!(tolerancia, tol);
    wr!(hore, h);
    wr!(dole, d);
    wr!(lavo, l);
    wr!(pravo, p);
}

/// non_key -- GEO.PAS: clear the whole physical-key table.
#[no_mangle]
pub extern "C" fn non_key() {
    unsafe {
        let base = ptr::addr_of_mut!(klx[0]);
        for i in 0..129 {
            base.add(i).write(0);
        }
    }
}

/// key_swap -- GEO.PAS: set one physical-key table entry.
#[no_mangle]
pub extern "C" fn key_swap(cisl: c_ushort, stav: c_int) {
    unsafe {
        ptr::addr_of_mut!(klx[cisl as usize]).write(stav as c_ushort);
    }
}

/// zmack -- GEO.PAS: is physical key `cisl` down?
#[no_mangle]
pub extern "C" fn zmack(cisl: c_ushort) -> c_int {
    rd!(klx)[cisl as usize] as c_int
}

/// sipka_fake -- GEO.PAS: step in `pseudo` direction by sipkastep, clamp.
#[no_mangle]
pub extern "C" fn sipka_fake(pseudo: c_ushort, sipx: *mut c_ushort, sipy: *mut c_ushort) {
    wr!(last, pseudo);
    let ep = rd!(sipkastep);
    unsafe {
        let mut x = sipx.read();
        let mut y = sipy.read();
        match pseudo {
            0x4800 => y = (y as i32 - ep as i32) as u16,
            0x5000 => y = (y as i32 + ep as i32) as u16,
            0x4b00 => x = (x as i32 - ep as i32) as u16,
            0x4d00 => x = (x as i32 + ep as i32) as u16,
            _ => {}
        }
        if x < rd!(sipkaminx) {
            x = rd!(sipkaminx);
        }
        if y < rd!(sipkaminy) {
            y = rd!(sipkaminy);
        }
        if x > rd!(sipkamaxx) {
            x = rd!(sipkamaxx);
        }
        if y > rd!(sipkamaxy) {
            y = rd!(sipkamaxy);
        }
        sipx.write(x);
        sipy.write(y);
    }
}

/// sipka_spat -- GEO.PAS: reverse the last sipka_fake.
#[no_mangle]
pub extern "C" fn sipka_spat(sipx: *mut c_ushort, sipy: *mut c_ushort) {
    let lastv = rd!(last);
    let ep = rd!(sipkastep);
    unsafe {
        let mut x = sipx.read();
        let mut y = sipy.read();
        match lastv {
            0x4800 => y = (y as i32 + ep as i32) as u16,
            0x5000 => y = (y as i32 - ep as i32) as u16,
            0x4b00 => x = (x as i32 + ep as i32) as u16,
            0x4d00 => x = (x as i32 - ep as i32) as u16,
            _ => {}
        }
        sipx.write(x);
        sipy.write(y);
    }
}

/// keypressed -- geo's Jxgraf.Keypressed: a pending key word is queued.
#[no_mangle]
pub extern "C" fn keypressed() -> c_int {
    if rd!(g_auto_key_pending) != 0 {
        1
    } else {
        0
    }
}

/// ckey -- txt.key(): return the pending DOS key word and clear it.
#[no_mangle]
pub extern "C" fn ckey() -> c_ushort {
    let v = rd!(g_auto_key_pending);
    wr!(g_auto_key_pending, 0);
    v
}

/// get_keyboard -- GEO.PAS: feed the pending DOS key word into klx[].  A
/// release/break (scan >= 128) clears the key; 0x4d00 press -> scan 77,
/// 0xcd00 release -> scan 205.  Does NOT clear g_auto_key_pending (ckey does).
#[no_mangle]
pub extern "C" fn get_keyboard() {
    if rd!(g_auto_key_pending) != 0 {
        let klu = (rd!(g_auto_key_pending) >> 8) as u16; /* scan code  */
        if klu >= 128 {
            unsafe {
                ptr::addr_of_mut!(klx[klu as usize - 128]).write(0);
            }
        } else {
            unsafe {
                ptr::addr_of_mut!(klx[klu as usize]).write(1);
            }
        }
        if klu == 203 || klu == 205 {
            non_key();
        }
    }
}

/// pl -- LOAD135.PAS: advance the panak pose-frame index into its range.
#[no_mangle]
pub extern "C" fn pl(stav: u8) {
    wr!(poloha, ((rd!(poloha) as i32) + 1) as u8);
    match stav {
        1 => {
            let v = rd!(poloha);
            if v > 3 {
                wr!(poloha, 0);
            }
        }
        2 => {
            let v = rd!(poloha);
            if v < 3 || v > 7 {
                wr!(poloha, 4);
            }
        }
        3 => {
            let v = rd!(poloha);
            if v < 7 || v > 11 {
                wr!(poloha, 8);
            }
        }
        4 => {
            let v = rd!(poloha);
            if v < 11 || v > 19 {
                wr!(poloha, 12);
            }
        }
        5 => {
            let v = rd!(poloha);
            if v < 19 || v > 27 {
                wr!(poloha, 20);
            }
        }
        6 => {
            let v = rd!(poloha);
            if v < 27 || v > 35 {
                wr!(poloha, 28);
            }
        }
        7 => {
            let v = rd!(poloha);
            if v < 40 || v > 43 {
                wr!(poloha, 40);
            }
        }
        _ => {}
    }
}

/// po -- POCHECK3.INC: 1 = the cell blocks (wall/opaque pixel).
#[no_mangle]
pub extern "C" fn po(a1: c_uint, a2: c_uint) -> c_int {
    let a1v = (a1 + 3) as c_uint;
    let b1 = a1v / 16;
    let b2 = (a2 + 16) / 16;
    if b1 > MIE_X as c_uint || b2 > MIE_Y as c_uint {
        return 0;
    }
    let stg: &TStage = unsafe { &*ptr::addr_of!(st) };
    let mie = stg.mie[b1 as usize][b2 as usize];
    if mie <= rd!(g_inusable) {
        return 1;
    }
    let te = unsafe { ptr::addr_of_mut!(g_te[0]) };
    if unsafe { getcol(a1v, a2, mie as c_uint, te) } == 13 {
        return 1;
    }
    0
}

/// po3 -- POCHECK3.INC: like po() but both tile index and the getcol local x
/// are word-wrapped (Pascal `word` subtraction) before the bounds guard.
#[no_mangle]
pub extern "C" fn po3(a1: c_uint, a2: c_uint) -> c_int {
    let ua1 = (a1 as c_ushort) as c_uint; /* word wrap */
    let ua2 = (a2 as c_ushort) as c_uint;
    let b1 = (ua1 + 3) / 16;
    let b2 = (ua2 + 16) / 16;
    if b1 > MIE_X as c_uint || b2 > MIE_Y as c_uint {
        return 0;
    }
    let stg: &TStage = unsafe { &*ptr::addr_of!(st) };
    let mie = stg.mie[b1 as usize][b2 as usize];
    if mie <= rd!(g_inusable) {
        return 1;
    }
    let gx = (ua1 + 3) % 16;
    let te = unsafe { ptr::addr_of_mut!(g_te[0]) };
    if unsafe { getcol(gx, ua2 % 16, mie as c_uint, te) } == 13 {
        return 1;
    }
    0
}

/// time_out -- SI35.PAS level life-timer countdown.  Faithful port.
#[no_mangle]
pub extern "C" fn time_out() {
    wr!(g_time_out_calls, rd!(g_time_out_calls) + 1);
    if rd!(g_cfg).timer == 0 {
        return;
    }
    unsafe {
        let t = ptr::addr_of_mut!(TIME_OUT_TICKS);
        let v = t.read() + 1;
        t.write(v);
        if v % 30 != 0 {
            return;
        }
    }
    {
        let mut cfg = rd!(g_cfg);
        cfg.timer = (cfg.timer as i32 - 1) as u16;
        wr!(g_cfg, cfg);
    }
    wr!(g_time_out_drained, rd!(g_time_out_drained) + 1);
    if rd!(g_cfg).timer == 0 {
        wr!(zivoty, 0);
        unsafe {
            strata_zivota();
        }
    }
}

/// sipka_fake2 -- GEO.PAS: step `pr` by `krok` in `pseudo`, clamp; return 1 if
/// it fit, 0 if a bound was hit.  Reads x/y into locals, writes them back.
#[no_mangle]
pub extern "C" fn sipka_fake2(pseudo: c_ushort, pr: *mut TPredmet, krok: c_ushort) -> c_int {
    if pr.is_null() {
        return 0;
    }
    unsafe {
        let mut x = (*pr).x;
        let mut y = (*pr).y;
        match pseudo {
            0x4800 => y = (y as i32 - krok as i32) as u16,
            0x5000 => y = (y as i32 + krok as i32) as u16,
            0x4b00 => x = (x as i32 - krok as i32) as u16,
            0x4d00 => x = (x as i32 + krok as i32) as u16,
            _ => {}
        }
        (*pr).x = x;
        (*pr).y = y;
        if x < rd!(sipkaminx) || y < rd!(sipkaminy) || x > rd!(sipkamaxx) || y > rd!(sipkamaxy) {
            0
        } else {
            1
        }
    }
}

/// sipka_fakex -- GEO.PAS: step `pr` by `step`, clamp; return 1 if a bound was
/// hit (clamped), 0 if it moved free.  Reads x/y into locals, writes back.
#[no_mangle]
pub extern "C" fn sipka_fakex(pseudo: c_ushort, step: c_ushort, pr: *mut TPredmet) -> c_int {
    if pr.is_null() {
        return 0;
    }
    unsafe {
        let mut x = (*pr).x;
        let mut y = (*pr).y;
        let mut hit: c_int = 0;
        match pseudo {
            0x4800 => y = (y as i32 - step as i32) as u16,
            0x5000 => y = (y as i32 + step as i32) as u16,
            0x4b00 => x = (x as i32 - step as i32) as u16,
            0x4d00 => x = (x as i32 + step as i32) as u16,
            _ => {}
        }
        if x < rd!(sipkaminx) {
            x = rd!(sipkaminx);
            hit = 1;
        }
        if y < rd!(sipkaminy) {
            y = rd!(sipkaminy);
            hit = 1;
        }
        if x > rd!(sipkamaxx) {
            x = rd!(sipkamaxx);
            hit = 1;
        }
        if y > rd!(sipkamaxy) {
            y = rd!(sipkamaxy);
            hit = 1;
        }
        (*pr).x = x;
        (*pr).y = y;
        hit
    }
}

/// incsx -- SI35.PAS: move object `pr` one step in direction `plus`
/// (0=left, 1=right, 2=up, 3=down) by `speed`.
#[no_mangle]
pub extern "C" fn incsx(plus: u8, pr: *mut TPredmet, speed: c_ushort) {
    match plus {
        0 => {
            sipka_fake2(0x4b00, pr, speed);
        }
        1 => {
            sipka_fake2(0x4d00, pr, speed);
        }
        2 => {
            sipka_fake2(0x4800, pr, speed);
        }
        3 => {
            sipka_fake2(0x5000, pr, speed);
        }
        _ => {}
    }
}

/// gravitacia -- SI35.PAS: if the two feet tiles below the object are solid,
/// step it down one `inf1`; return 1 if it moved.
#[no_mangle]
pub extern "C" fn gravitacia(pr: *mut TPredmet) -> c_int {
    if pr.is_null() {
        return 0;
    }
    unsafe {
        let x = (*pr).x as c_uint;
        let y = (*pr).y as c_uint;
        if po3(x + 4, y) != 0 && po3((x as i32 - 12) as c_uint, y) != 0 {
            incsx(3, pr, (*pr).inf1);
            1
        } else {
            0
        }
    }
}

/// smeruj -- SI35.PAS: attempt a `step` move; returns 1 = cannot pass.  Dead
/// code in the original (never called) but kept for faithfulness.
#[allow(dead_code)]
#[no_mangle]
pub extern "C" fn smeruj(
    num: c_ushort,
    step: c_ushort,
    v: *mut TPredmet,
    test_texture: c_int,
) -> c_int {
    if v.is_null() {
        return 0;
    }
    let mut t: TPredmet = unsafe { ptr::addr_of!(*v).read() };
    t.change = 0;
    t.visible = 0;
    t.useanim = 0;
    let b = sipka_fakex(num, step, v);
    if b == 0 && test_texture != 0 {
        let x2 = (((unsafe { (*v).x } as i32) - 6) / 16) as usize;
        let y2 = ((unsafe { (*v).y } as i32) + 6) / 16;
        let x3 = ((unsafe { (*v).x } as i32) + 6) / 16;
        let y3 = ((unsafe { (*v).y } as i32) / 16) + 1;
        let stg: &TStage = unsafe { &*ptr::addr_of!(st) };
        if stg.mie[x2][y2 as usize] > rd!(g_inusable)
            || stg.mie[x2][y3 as usize] > rd!(g_inusable)
            || stg.mie[x3 as usize][y2 as usize] > rd!(g_inusable)
            || stg.mie[x3 as usize][y3 as usize] > rd!(g_inusable)
        {
            return 1;
        }
    }
    if b == 0 {
        unsafe {
            (*v).x = t.x;
            (*v).y = t.y;
        }
    }
    b
}

/// zmen_obrazok -- SI35.PAS: swap an object's sprite `obr` with its target
/// `inf4`, clearing inf7.  Dead code in the original; kept for faithfulness.
#[allow(dead_code)]
#[no_mangle]
pub extern "C" fn zmen_obrazok(f: u8) {
    unsafe {
        let gv = &mut *ptr::addr_of_mut!(g_vec);
        let t = gv[f as usize].obr;
        gv[f as usize].obr = gv[f as usize].inf4;
        gv[f as usize].inf4 = t;
        gv[f as usize].inf7 = 0;
    }
}

/// movement -- SI35.PAS fireball / ballistic projectile.  Faithful port of the
/// engine.c copy (x/y advance, on-target "fire": erase + fling off-screen, then
// respawn after inf4 steps).
#[no_mangle]
pub extern "C" fn movement(f: c_ushort, v: *mut TPredmet, which: c_int) {
    if v.is_null() {
        return;
    }
    unsafe {
        if (*v).visible != 0 {
            (*v).visible = 0;
            (*v).change = 1;
            if which == 0 {
                (*v).x = ((*v).x as i32 + 1) as u16;
                (*v).x = 640;
            } else {
                (*v).y = ((*v).y as i32 + 1) as u16;
                (*v).y = 640;
            }
        }
        (*v).inf5 = ((*v).inf5 as i32 + 1) as u16;
        if (*v).inf5 >= (*v).inf4 {
            (*v).inf5 = 0;
            (*v).visible = 1;
            (*v).x = (*v).oox;
            (*v).y = (*v).ooy;
            (*v).ox = (*v).x;
            (*v).oy = (*v).y;
        }
    }
    let _ = f;
}

/// object_movement -- SI35.PAS per-object movement + change-detect.  Runs on
/// the (anim_count==2 or ==4) frames.  Faithful port of the engine.c copy.
#[no_mangle]
pub extern "C" fn object_movement() {
    let mut gv_base: *mut TPredmet = unsafe { ptr::addr_of_mut!(g_vec[0]) };
    let nahn = rd!(g_nahrane_veci);
    let room = rd!(g_miestnost);
    let stg: &TStage = unsafe { &*ptr::addr_of!(st) };
    let mut f: c_ushort = 1;
    while f <= nahn {
        let fv = unsafe { gv_base.add(f as usize) };
        if unsafe { (*fv).mie } != room {
            f += 1;
            continue;
        }
        if rd!(g_freez_time) != 0 && unsafe { (*fv).c[2] } == b'S' {
            f += 1;
            continue;
        }
        let c1 = unsafe { (*fv).c[1] };
        let c0 = unsafe { (*fv).c[0] };
        let funk = unsafe { (*fv).funk };
        if !(c1 == b'A' || (c0 != b'W' && c0 != b'V' && funk > 0)) {
            f += 1;
            continue;
        }

        match funk {
            12 => {
                /* nahodne pohyblivy -- random walker */
                let dir = unsafe { (*fv).inf3 } as u8;
                match dir {
                    0 => {
                        sipka_fakex(0x4b00, unsafe { (*fv).inf2 }, fv);
                        unsafe {
                            (*fv).smer = 1;
                        }
                    }
                    1 => {
                        sipka_fakex(0x4d00, unsafe { (*fv).inf2 }, fv);
                        unsafe {
                            (*fv).smer = 0;
                        }
                    }
                    2 => {
                        sipka_fakex(0x5000, unsafe { (*fv).inf2 }, fv);
                    }
                    _ => {
                        sipka_fakex(0x4800, unsafe { (*fv).inf2 }, fv);
                    }
                }
                unsafe {
                    (*fv).inf4 = cc_subw((*fv).inf4, (*fv).inf2);
                }
                if unsafe { (*fv).inf1 } == 0 {
                    if unsafe { (*fv).x } > 598
                        || unsafe { (*fv).x } < 10
                        || unsafe { (*fv).y } < 10
                        || unsafe { (*fv).y } > 392
                        || unsafe { (*fv).inf4 } < 4
                    {
                        if unsafe { (*fv).x } > 598 {
                            unsafe {
                                (*fv).x = 598;
                            }
                        }
                        if unsafe { (*fv).x } < 10 {
                            unsafe {
                                (*fv).x = 10;
                            }
                        }
                        if unsafe { (*fv).y } > 392 {
                            unsafe {
                                (*fv).y = 392;
                            }
                        }
                        if unsafe { (*fv).y } < 10 {
                            unsafe {
                                (*fv).y = 10;
                            }
                        }
                        unsafe {
                            (*fv).inf3 = cc_random(4);
                        }
                        unsafe {
                            (*fv).inf4 = (cc_random(200) as i32 + 20) as u16;
                        }
                    }
                } else {
                    let ax1 = ((unsafe { (*fv).x } as i32) - 6) / 16;
                    let ay1 = (unsafe { (*fv).y } as i32) / 16;
                    let ax2 = ((unsafe { (*fv).x } as i32) + 6) / 16;
                    let ay2 = ((unsafe { (*fv).y } as i32) + 13) / 16;
                    if unsafe { (*fv).x } > 598
                        || unsafe { (*fv).x } < 10
                        || unsafe { (*fv).y } < 10
                        || unsafe { (*fv).y } > 392
                        || unsafe { (*fv).inf4 } < 4
                        || stg.mie[ax1 as usize][ay1 as usize] > rd!(g_inusable)
                        || stg.mie[ax2 as usize][ay2 as usize] > rd!(g_inusable)
                    {
                        match unsafe { (*fv).inf3 } {
                            0 => unsafe {
                                cc_inc1(&mut (*fv).x);
                                sipka_fakex(0x4d00, unsafe { (*fv).inf2 }, fv);
                            },
                            1 => unsafe {
                                cc_dec1(&mut (*fv).x);
                                sipka_fakex(0x4b00, unsafe { (*fv).inf2 }, fv);
                            },
                            2 => unsafe {
                                cc_dec1(&mut (*fv).y);
                                sipka_fakex(0x4800, unsafe { (*fv).inf2 }, fv);
                            },
                            _ => unsafe {
                                cc_inc1(&mut (*fv).y);
                                sipka_fakex(0x5000, unsafe { (*fv).inf2 }, fv);
                            },
                        }
                        unsafe {
                            (*fv).inf5 = (*fv).inf3;
                        }
                        loop {
                            unsafe {
                                (*fv).inf3 = cc_random(4);
                            }
                            if unsafe { (*fv).inf3 } != unsafe { (*fv).inf5 } {
                                break;
                            }
                        }
                        unsafe {
                            (*fv).inf4 = cc_random(200);
                        }
                    }
                }
            }
            2 => {
                /* horizontal oscillator between inf1..inf2 */
                if unsafe { (*fv).inf1 } > unsafe { (*fv).x } {
                    unsafe {
                        (*fv).smer = 0;
                    }
                }
                if unsafe { (*fv).inf2 } < unsafe { (*fv).x } {
                    unsafe {
                        (*fv).smer = 1;
                    }
                }
                if unsafe { (*fv).smer } != 0 {
                    incsx(0, fv, unsafe { (*fv).inf3 });
                } else {
                    incsx(1, fv, unsafe { (*fv).inf3 });
                }
            }
            3 => {
                /* vertical oscillator between inf1..inf2 */
                if unsafe { (*fv).inf1 } > unsafe { (*fv).y } {
                    unsafe {
                        (*fv).inf7 = 1;
                    }
                }
                if unsafe { (*fv).inf2 } < unsafe { (*fv).y } {
                    unsafe {
                        (*fv).inf7 = 0;
                    }
                }
                incsx((unsafe { (*fv).inf7 } as i32 + 2) as u8, fv, unsafe {
                    (*fv).inf3
                });
            }
            4 => {
                /* gravity walker (horizontal choice at edges) */
                if gravitacia(fv) == 0 {
                    let hit = po3(
                        (unsafe { (*fv).x } as i32 + 4) as c_uint,
                        (unsafe { (*fv).y } as i32 - 12) as c_uint,
                    ) != 0
                        && po3(
                            (unsafe { (*fv).x } as i32 - 12) as c_uint,
                            (unsafe { (*fv).y } as i32 - 12) as c_uint,
                        ) != 0;
                    let sipx: c_ushort = if unsafe { (*fv).smer } != 0 {
                        0x4b00
                    } else {
                        0x4d00
                    };
                    if sipka_fake2(sipx, fv, unsafe { (*fv).inf1 }) == 0 {
                        unsafe {
                            (*fv).x = (*fv).inf5;
                            (*fv).y = (*fv).inf6;
                        }
                    } else {
                        gravitacia(fv);
                    }
                    let _ = hit;
                }
            }
            5 => {
                /* gravity walker variant */
                if gravitacia(fv) == 0 {
                    if po3(
                        (unsafe { (*fv).x } as i32 - 11) as c_uint,
                        (unsafe { (*fv).y } as i32 - 3) as c_uint,
                    ) == 0
                    {
                        unsafe {
                            (*fv).smer = 0;
                        }
                    } else if po3(
                        (unsafe { (*fv).x } as i32 + 3) as c_uint,
                        (unsafe { (*fv).y } as i32 - 3) as c_uint,
                    ) == 0
                    {
                        unsafe {
                            (*fv).smer = 1;
                        }
                    }
                    let sipx: c_ushort = if unsafe { (*fv).smer } != 0 {
                        0x4b00
                    } else {
                        0x4d00
                    };
                    if sipka_fake2(sipx, fv, unsafe { (*fv).inf1 }) == 0 {
                        unsafe {
                            (*fv).x = (*fv).inf5;
                            (*fv).y = (*fv).inf6;
                        }
                    } else {
                        gravitacia(fv);
                    }
                }
            }
            15 | 18 => {
                /* fireball / ballistic projectile */
                match unsafe { (*fv).inf1 } {
                    1 => {
                        if unsafe { (*fv).x } < unsafe { (*fv).inf2 } {
                            unsafe {
                                (*fv).x = cc_addw((*fv).x, (*fv).inf3);
                            }
                        } else {
                            movement(f, fv, 0);
                        }
                    }
                    2 => {
                        if unsafe { (*fv).x } > unsafe { (*fv).inf2 } {
                            unsafe {
                                (*fv).x = cc_subw((*fv).x, (*fv).inf3);
                            }
                        } else {
                            movement(f, fv, 0);
                        }
                    }
                    3 => {
                        if unsafe { (*fv).y } < unsafe { (*fv).inf2 } {
                            unsafe {
                                (*fv).y = cc_addw((*fv).y, (*fv).inf3);
                            }
                        } else {
                            movement(f, fv, 1);
                        }
                    }
                    4 => {
                        if unsafe { (*fv).y } > unsafe { (*fv).inf2 } {
                            unsafe {
                                (*fv).y = cc_subw((*fv).y, (*fv).inf3);
                            }
                        } else {
                            movement(f, fv, 1);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        f += 1;
    }

    /* change detection + panak proximity (SI35.PAS panak tail). */
    let mut shut: c_int = 0;
    let mut f: c_ushort = 1;
    while f <= nahn {
        let fv = unsafe { gv_base.add(f as usize) };
        if unsafe { (*fv).ox } != unsafe { (*fv).x } || unsafe { (*fv).oy } != unsafe { (*fv).y } {
            unsafe {
                (*fv).change = 1;
            }
        } else {
            unsafe {
                (*fv).change = 0;
            }
        }
        if unsafe { (*fv).mie } == room
            && (unsafe { (*fv).x } as i32) > (rd!(si_x) as i32) - 24
            && (unsafe { (*fv).x } as i32) < (rd!(si_x) as i32) + 36
            && (unsafe { (*fv).y } as i32) > (rd!(si_y) as i32) - 24
            && (unsafe { (*fv).y } as i32) < (rd!(si_y) as i32) + 36
            && (unsafe { (*fv).change } != 0 || unsafe { (*fv).c[1] } == b'A')
        {
            shut = 1;
        }
        f += 1;
    }
    wr!(g_shut_down_siriel, shut);
}

/// panak -- SI35.PAS panak core.  The characteristic redraw is done by
/// draw_panak() inside draw_state(); we keep the time_out + anim_count parity
/// here.  Faithful port of the engine.c copy.
#[no_mangle]
pub extern "C" fn panak() {
    time_out();
    wr!(anim_count, rd!(anim_count) + 1);
    let ac = rd!(anim_count);
    if ac == 4 || ac == 2 {
        wr!(bloing, rd!(bloing) + 1);
        if rd!(bloing) >= 4 {
            wr!(bloing, 0);
        }
        if ac == 4 {
            wr!(anim_count, 0);
            wr!(anic, rd!(anic) + 1);
            if rd!(anic) >= 4 {
                wr!(anic, 0);
            }
        }
        object_movement();
    }
    /* LOAD235.PAS panak -> check_visible(true): recompute each object's
    visibility from the discovery map g_bl every frame. */
    unsafe {
        check_visible(1);
    }
}

/// export_texture -- LOAD235.PAS:2035.  Reveal a single tile.  Faithful port.
#[no_mangle]
pub extern "C" fn export_texture(nx: c_int, ny: c_int) {
    if nx < 0 || nx > MIE_X as c_int || ny < 0 || ny > MIE_Y as c_int {
        return;
    }
    let gbl: &mut [[u8; 27]; 40] = unsafe { &mut *ptr::addr_of_mut!(g_bl) };
    let stg: &TStage = unsafe { &*ptr::addr_of!(st) };
    if gbl[nx as usize][ny as usize] == 0 && stg.mie[nx as usize][ny as usize] < rd!(g_invisible) {
        gbl[nx as usize][ny as usize] = 1;
    }
}

/// aktivuj_texturu -- LOAD235.PAS:2046.  Maze stav 2/4 only: reveal the scan
/// window of not-yet-discovered tiles around the avatar.  Faithful port.
#[no_mangle]
pub extern "C" fn aktivuj_texturu() {
    let sx1 = rd!(g_cfg).scan_x1 as c_int;
    let sx2 = rd!(g_cfg).scan_x2 as c_int;
    let sy1 = rd!(g_cfg).scan_y1 as c_int;
    let sy2 = rd!(g_cfg).scan_y2 as c_int;
    if (rd!(st).stav != 2) && (rd!(st).stav != 4) {
        return;
    }
    if rd!(maze_bl_active) == 0 {
        return;
    }
    let si_xv = rd!(si_x) as c_int;
    let si_yv = rd!(si_y) as c_int;
    let a = if si_xv >= 8 { (si_xv - 8) / 16 } else { 0 };
    let mut b = (si_yv + 8) / 16;
    let mut c0 = a;
    if (c0 - sx1) < 0 {
        c0 = sx1;
    }
    if ((b - sy1) < 0) {
        b = sy1;
    }
    // NOTE: `e` must be built from the CLAMPED `c0` (mirrors C's `a` which is
    // clamped to sx1 before `e = a + sx2`).  Using the pre-clamp `a` here
    // under-counts the reveal window by one column when si_x is small
    // (a < sx1) and left the right-most reveal column (e.g. col 3) unrevealed.
    let e = c0 + sx2;
    let f = b + sy2;
    let e = if e > MIE_X as c_int {
        MIE_X as c_int
    } else {
        e
    };
    let f = if f > MIE_Y as c_int {
        MIE_Y as c_int
    } else {
        f
    };
    let gbl: &[[u8; 27]; 40] = unsafe { &*ptr::addr_of!(g_bl) };
    let mut cc = c0 - sx1;
    while cc <= e {
        let mut dd = b - sy1;
        while dd <= f {
            if gbl[cc as usize][dd as usize] == 0 {
                export_texture(cc, dd);
            }
            dd += 1;
        }
        cc += 1;
    }
}

/// padak_init -- GAME.INC: open the parachute sprite above the character.
#[no_mangle]
pub extern "C" fn padak_init() {
    wr!(padak_pose, 36);
    unsafe {
        init_charakter(
            rd!(resx),
            rd!(resy),
            ((rd!(si_x) as i32) + 2) as c_uint,
            ((rd!(si_y) as i32) - 14) as c_uint,
            36,
            39,
            cc_ar(),
        );
    }
}

/// padak(num) -- GAME.INC: draw the parachute pose cell 36+num.
#[no_mangle]
pub extern "C" fn padak(num: c_ushort) {
    wr!(padak_pose, (36 + num as i32) as c_int);
    unsafe {
        karakter(
            ((rd!(si_x) as i32) + 2) as c_uint,
            ((rd!(si_y) as i32) - 14) as c_uint,
            ((rd!(si_oldx) as i32) + 2) as c_uint,
            ((rd!(si_oldy) as i32) - 14) as c_uint,
            (36 + num as i32) as c_uint,
            39,
            cc_ar(),
        );
    }
}

/// padak_done -- GAME.INC: erase the parachute + character, then redraw the
/// character at its resting pose.  Faithful port.
#[no_mangle]
pub extern "C" fn padak_done() {
    wr!(padak_pose, 0);
    unsafe {
        vypni_charakter(
            ((rd!(si_x) as i32) + (rd!(px) as i32)) as c_uint,
            ((rd!(si_y) as i32) + (rd!(py) as i32)) as c_uint,
            rd!(si_buf) as c_uint,
            cc_ar(),
        );
        vypni_charakter(
            ((rd!(si_oldx) as i32) + 2) as c_uint,
            ((rd!(si_oldy) as i32) - 14) as c_uint,
            39,
            cc_ar(),
        );
        init_charakter(
            rd!(resx),
            rd!(resy),
            ((rd!(si_x) as i32) + (rd!(px) as i32)) as c_uint,
            ((rd!(si_y) as i32) + (rd!(py) as i32)) as c_uint,
            rd!(poloha) as c_uint,
            rd!(si_buf) as c_uint,
            cc_ar(),
        );
    }
}

/// padak_check -- GAME.INC: track the fall and open/close the parachute.
/// Faithful port of the engine.c copy.
#[no_mangle]
pub extern "C" fn padak_check() {
    if (rd!(si_y) as i32) > (rd!(si_oldy) as i32) {
        /* falling */
        if rd!(pad_pol) < 20 {
            wr!(pad_pol, rd!(pad_pol) + 1);
            match rd!(pad_pol) {
                19 => {
                    padak_init();
                }
                20 => {
                    padak(1);
                }
                _ => {}
            }
        } else {
            padak(2);
        }
    } else {
        /* landed / not falling    */
        if rd!(pad_pol) != 0 {
            if rd!(pad_pol) > 18 {
                padak_done();
            }
            wr!(pad_pol, 0);
        }
    }
}

/// help_in_game -- GAME.INC special-key handler.
#[no_mangle]
pub extern "C" fn help_in_game() {
    unsafe {
        info_ret_set(21);
    }
    wr!(help_pending_flag, 1);
}

/// maze_step -- GAME.INC maze loop (stav 2-5).  Faithful port.
#[no_mangle]
pub extern "C" fn maze_step() {
    if rd!(maze_done_flag) != 0 {
        return;
    }
    if rd!(rollup) == 0 {
        wr!(oldkey, 0);
    }
    wr!(cc_k, 0);
    unsafe {
        vypis_skore();
    }
    unsafe {
        get_keyboard();
    }
    let keyset = keypressed();
    if keyset != 0 {
        let kk = ckey();
        match kk {
            0x3b00 | 0x2368 => {
                help_in_game();
            }
            0x3e00 | 0x1970 => {}
            0x011b => {
                wr!(quit_pending_flag, 1);
            }
            0x1c0d | 0x3920 => {
                wr!(inv_pending_flag, 1);
            }
            _ => {}
        }
    }
    let mut kdir: c_ushort = 0;
    if zmack(75) != 0 {
        kdir = 0x4b00;
    } /* LEFT  */
    if zmack(77) != 0 {
        kdir = 0x4d00;
    } /* RIGHT */
    if zmack(72) != 0 {
        kdir = 0x4800;
    } /* UP    */
    if zmack(80) != 0 {
        kdir = 0x5000;
    } /* DOWN  */
    if kdir > 0 {
        match kdir {
            0x4b00 => {
                pl(2);
                sipka_fake(kdir, ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
            }
            0x4d00 => {
                pl(3);
                sipka_fake(kdir, ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
            }
            0x4800 => {
                pl(7);
                sipka_fake(kdir, ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
            }
            0x5000 => {
                pl(1);
                sipka_fake(kdir, ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
            }
            _ => {}
        }
        if (rd!(quit_pending_flag) == 0)
            && (po3(
                (rd!(si_x) as i32 - rd!(movx) as i32) as c_uint,
                (rd!(si_y) as i32 - rd!(movy) as i32) as c_uint,
            ) == 0
                || po3(
                    (rd!(si_x) as i32 + rd!(mova) as i32) as c_uint,
                    (rd!(si_y) as i32 - rd!(movy) as i32) as c_uint,
                ) == 0
                || po3(
                    (rd!(si_x) as i32 - rd!(movx) as i32) as c_uint,
                    (rd!(si_y) as i32) as c_uint,
                ) == 0
                || po3(
                    (rd!(si_x) as i32 + rd!(mova) as i32) as c_uint,
                    (rd!(si_y) as i32) as c_uint,
                ) == 0)
        {
            sipka_spat(ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
        }
        aktivuj_texturu();
    }
    unsafe {
        panak();
    }
    wr!(si_oldx, rd!(si_x));
    wr!(si_oldy, rd!(si_y));
    wr!(oldpol, rd!(poloha) as u16);
    unsafe {
        zisti_vec();
    }
    if rd!(g_the_koniec) != 0 || rd!(g_restart) != 0 {
        wr!(maze_done_flag, 1);
    }
    let sc = rd!(step_count);
    if sc % 25 == 0 { /* DBG log dropped (stderr-only, no PPM impact) */ }
    wr!(step_count, sc + 1);
}

/// arcade_step -- GAME.INC arcade loop (stav 1).  Faithful port, incl. the
/// gravity / jump / edge logic.
#[no_mangle]
pub extern "C" fn arcade_step() {
    let mut truth: c_int = 0;
    if rd!(arc_done_flag) != 0 {
        return;
    }
    if rd!(win_now_flag) != 0 {
        unsafe {
            accomplished();
        }
        wr!(win_now_flag, 0);
    }
    if rd!(rollup) == 0 {
        wr!(oldkey, 0);
    }
    wr!(cc_k, 0);
    unsafe {
        vypis_skore();
    }
    let keyset = keypressed();
    if keyset != 0 {
        unsafe {
            get_keyboard();
        }
        let kk = ckey();
        let mut k2: c_ushort = 0;
        match kk {
            0x3920 | 0x1c0d => {
                if truth == 0 || rd!(rolldown) == 0 {
                    wr!(inv_pending_flag, 1);
                }
            }
            0x3b00 | 0x2368 | 0x2348 => {
                help_in_game();
            }
            0x3e00 | 0x1970 | 0x1950 => {}
            0x011b => {
                wr!(quit_pending_flag, 1);
            }
            0x3f00 | 0x0762 => {}
            0x4800 | 0x4b00 | 0x4d00 | 0x5000 | 0x4700 | 0x4900 | 0x5100 | 0x4f00 => {
                k2 = kk;
            }
            _ => {}
        }
        wr!(cc_k, 0);
        if rd!(joystick_able) != 0 {
            if k2 > 0 {
                wr!(cc_k, k2);
            }
            match rd!(cc_k) {
                0x5000 => unsafe {
                    non_key();
                },
                0x4900 => {
                    if rd!(rollup) == 0 && rd!(rolldown) == 0 {
                        wr!(rollup, rd!(rolling) as i32);
                    }
                    wr!(cc_k, 0x4d00);
                }
                0x4700 => {
                    if rd!(rollup) == 0 && rd!(rolldown) == 0 {
                        wr!(rollup, rd!(rolling) as i32);
                    }
                    wr!(cc_k, 0x4b00);
                }
                0x4f00 => {
                    wr!(cc_k, 0x4b00);
                }
                0x5100 => {
                    wr!(cc_k, 0x4d00);
                }
                0x4800 => {
                    if rd!(rollup) == 0 && rd!(rolldown) == 0 {
                        wr!(rollup, rd!(rolling) as i32);
                    }
                    wr!(cc_k, 0);
                }
                _ => {}
            }
            wr!(k2, 0);
        }
    }
    let old5 = zmack(75);
    let old7 = zmack(77);
    unsafe {
        get_keyboard();
    }
    if zmack(75) != 0 {
        wr!(cc_k, 0x4b00);
        if old7 != 0 {
            unsafe {
                key_swap(77, 0);
            }
        }
    }
    if zmack(77) != 0 {
        wr!(cc_k, 0x4d00);
        if old5 != 0 {
            unsafe {
                key_swap(75, 0);
            }
        }
    }
    if zmack(80) != 0 || zmack(28) != 0 || zmack(57) != 0 {
        wr!(cc_k, 0x5000);
        unsafe {
            non_key();
        }
    }
    if zmack(60) != 0 {
        wr!(cc_k, 0x3c00);
    }
    if zmack(61) != 0 {
        wr!(cc_k, 0x3d00);
    }
    if rd!(cc_k) > 0 {
        unsafe {
            sipka_fake(rd!(cc_k), ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
        }
    }
    if zmack(72) != 0 && rd!(rollup) == 0 && rd!(rolldown) == 0 {
        wr!(rollup, rd!(rolling) as i32);
    }
    match rd!(cc_k) {
        0x4b00 => {
            if rd!(rollup) == 0 {
                pl(2);
            } else {
                wr!(oldkey, 5);
            }
        }
        0x4d00 => {
            if rd!(rollup) == 0 {
                pl(3);
            } else {
                wr!(oldkey, 6);
            }
        }
        _ => {}
    }
    if rd!(rollup) > 0 {
        wr!(rollup, rd!(rollup) as i32 - 1);
        if rd!(rollup) as i32 > rd!(gravity) as i32 {
            unsafe {
                sipka_fake(0x4800, ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
            }
        }
        if rd!(smart_jump) != 0
            && (rd!(rollup) as i32) < (rd!(gravity) as i32)
            && (rd!(si_y) as i32) <= (rd!(si_oldy) as i32)
        {
            wr!(same, rd!(same) as i32 + 1);
            if rd!(same) == 1 {
                wr!(rollup, 0);
                wr!(same, 0);
            }
        }
        if rd!(oldkey) < 5 {
            pl(4);
        } else {
            pl(rd!(oldkey) as u8);
        }
        let b: c_ushort = if (rd!(si_x) as i32) < 3 {
            1
        } else {
            ((rd!(si_x) as i32) - 2) as u16
        };
        let c: c_ushort = if (rd!(si_y) as i32) < 15 {
            3
        } else {
            ((rd!(si_y) as i32) - 14) as u16
        };
        if po3(b as c_uint, c as c_uint) == 0
            || po3((rd!(si_x) as i32 + 3) as c_uint, c as c_uint) == 0
        {
            wr!(rollup, 0);
        }
    } else {
        wr!(same, 0);
    }
    truth = unsafe { po(rd!(si_x) as c_uint, rd!(si_y) as c_uint) };
    if truth != 0 && (rd!(rollup) as i32) < (rd!(gravity) as i32) - 5 && rd!(lifting) == 0 {
        unsafe {
            sipka_fake(0x5000, ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
        }
    }
    wr!(rolldown, unsafe {
        po(rd!(si_x) as c_uint, rd!(si_y) as c_uint)
    });
    if rd!(rolldown) == 0 {
        unsafe {
            sipka_fake(0x4800, ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
        }
    }
    /* RELEASE THE GLIDE: on letting go of a side key the horizontal drift
    stops (matches the shipped game).  Gates the glide on the key actually
    being held, so `oldkey` survives the release. */
    if rd!(rollup) > 0 && rd!(cc_k) == 0 && (zmack(75) != 0 || zmack(77) != 0) {
        if rd!(oldkey) == 5 {
            unsafe {
                sipka_fake(0x4b00, ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
            }
        }
        if rd!(oldkey) == 6 {
            unsafe {
                sipka_fake(0x4d00, ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
            }
        }
    }
    if po3(
        (rd!(si_x) as i32 - 5) as c_uint,
        (rd!(si_y) as i32 - 12) as c_uint,
    ) == 0
    {
        unsafe {
            sipka_fake(0x4d00, ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
        }
    }
    if po3(
        (rd!(si_x) as i32 + 6) as c_uint,
        (rd!(si_y) as i32 - 12) as c_uint,
    ) == 0
    {
        unsafe {
            sipka_fake(0x4b00, ptr::addr_of_mut!(si_x), ptr::addr_of_mut!(si_y));
        }
    }
    if rd!(rollup) == 0
        && (rd!(rolldown) == 0 || truth == 0)
        && (rd!(cc_k) == 0x4800 || rd!(cc_k) == 0x4b34 || rd!(cc_k) == 0x4d36)
    {
        wr!(rollup, rd!(rolling) as i32);
    }
    if rd!(rollup) == 0 {
        if rd!(cc_k) == 0 {
            wr!(pom, rd!(pom) as i32 + 1);
        } else {
            wr!(pom, 0);
        }
        if rd!(pom) > 3 {
            wr!(pom, 0);
            pl(1);
        }
    }
    if rd!(rollup) == 1 {
        wr!(pom, 4);
        unsafe {
            key_swap(72, 0);
        }
    }
    unsafe {
        panak();
    }
    unsafe {
        padak_check();
    }
    wr!(si_oldx, rd!(si_x));
    wr!(si_oldy, rd!(si_y));
    wr!(oldpol, rd!(poloha) as u16);
    unsafe {
        zisti_vec();
    }
    if rd!(g_the_koniec) != 0 || rd!(g_restart) != 0 {
        wr!(arc_done_flag, 1);
    }
}

/// hra_step_local -- GAME.INC: dispatch to arcade/maze by st.stav.
#[no_mangle]
pub extern "C" fn hra_step_local() {
    let sc = rd!(step_count);
    if sc % 25 == 0 { /* DBG log dropped (stderr-only, no PPM impact) */ }
    wr!(step_count, sc + 1);
    match rd!(st).stav {
        1 => unsafe {
            arcade_step();
        },
        2 | 3 | 4 | 5 => unsafe {
            maze_step();
        },
        _ => {}
    }
}

/// zisti_vec -- LOAD235.PAS: discover the pointed-at object and run its effect.
/// The pixel pickup animation + DBG logs are dropped (draw_state redraws the
/// scene every frame; stderr-only logs never touch the framebuffer).
#[no_mangle]
pub extern "C" fn zisti_vec() {
    wr!(px16, ((rd!(px) as i32) + 12) as u16);
    wr!(py16, ((rd!(py) as i32) + 12) as u16);
    let mut vecicka: c_int = 0;
    let mut clr: c_int = 0;
    let mut mov: c_ushort = 0;
    let si_yv = rd!(si_y) as i32;
    let si_xv = rd!(si_x) as i32;
    let pxv = rd!(px) as i32;
    let pyv = rd!(py) as i32;
    let px16v = rd!(px16) as i32;
    let py16v = rd!(py16) as i32;
    let yy: c_ushort = if si_yv + pyv > 14 {
        ((si_yv + pyv - 14) as i32) as u16
    } else {
        0
    };
    let xx: c_ushort = if si_xv + pxv > 14 {
        ((si_xv + pxv - 14) as i32) as u16
    } else {
        0
    };
    let nahn = rd!(g_nahrane_veci);
    let room = rd!(g_miestnost);
    let gv_base: *mut TPredmet = unsafe { ptr::addr_of_mut!(g_vec[0]) };
    let mut f: c_ushort = 1;
    while f <= nahn {
        let fv = unsafe { gv_base.add(f as usize) };
        if unsafe { (*fv).mie } == room
            && ((si_xv + px16v) as i32) >= (unsafe { (*fv).x } as i32)
            && (xx as i32) <= (unsafe { (*fv).x } as i32)
            && (yy as i32) <= (unsafe { (*fv).y } as i32)
            && ((si_yv + py16v) as i32) >= (unsafe { (*fv).y } as i32)
        {
            vecicka = 1;
            clr = 1;
            mov = f;
            break;
        } else {
            mov = 0;
        }
        f += 1;
    }
    if vecicka == 0 && clr != 0 {
        clr = 0;
        mov = 0;
    }
    wr!(g_mov, mov);
    if mov != 0 {
        let fv = unsafe { gv_base.add(mov as usize) };
        if unsafe { (*fv).c[0] } == b'Y' {
            unsafe {
                use_vec(mov);
            }
        }
    }
    if mov != 0 {
        let fv = unsafe { gv_base.add(mov as usize) };
        if unsafe { (*fv).take } == 3 && rd!(g_the_koniec) == 0 {
            let sco = unsafe { (*fv).inf1 } as c_int;
            wr!(score, rd!(score) + sco);
            unsafe {
                cc_zhasni_vec(gv_base.add(mov as usize));
            }
            unsafe {
                (*fv).mie = 2;
            }
            unsafe {
                (*fv).visible = 0;
            }
            mov = 0;
            let mut najdene: c_int = 1;
            if rd!(ok) == 0 {
                match rd!(completer) {
                    0 => {
                        najdene = 0;
                    }
                    1 => {
                        let mut ff: c_ushort = 1;
                        while ff <= nahn {
                            let fvv = unsafe { gv_base.add(ff as usize) };
                            if unsafe { (*fvv).c[0] } == b'Z'
                                && unsafe { (*fvv).mie } != 0
                                && unsafe { (*fvv).mie } != 2
                            {
                                najdene = 0;
                            }
                            ff += 1;
                        }
                    }
                    2 => {
                        let mut ff: c_ushort = 1;
                        while ff <= nahn {
                            let fvv = unsafe { gv_base.add(ff as usize) };
                            if unsafe { (*fvv).c[0] } == b'Z'
                                && unsafe { (*fvv).mie } != 0
                                && unsafe { (*fvv).mie } != 2
                                && unsafe { (*fvv).c[3] } >= b'A'
                                && unsafe { (*fvv).c[3] } <= b'Z'
                            {
                                najdene = 0;
                            }
                            ff += 1;
                        }
                    }
                    _ => {}
                }
            }
            if najdene != 0 && rd!(ok) == 0 {
                unsafe {
                    accomplish();
                };
                wr!(ok, 1);
            } else {
                unsafe {
                    pust(1);
                }
            }
        }
    }
    // (void)use_lift; -- use_lift is unused, like the C copy.
}

// ---------------------------------------------------------------------------
// ENGINE_STEP SLICE -- the run-loop state machine (SI35.PAS es_state) plus the
// loaders / FLI intro / draw_state split OUT of engine.c.
//
// Split OUT of engine.c (the "engine_step" slice) and ported here.
// engine_cc.c carries the all-C baseline copy (rust=[]); when rust=["engine_cc"]
// this file is what the C linker resolves.  The thin FPC-named engine_step()
// shim in engine.c just forwards to engine_step_core() (defined here), so
// host_engine.c keeps linking P$SIRIEL3_$$_ENGINE_STEP with NO changes.
//
// Faithfulness contract: every state write (es_state / es_selector / gen /
// step_in_state / boot_done / level_loaded_for / g_flic_* / the inventory &
// [TEXT] dialog flags), every menu/dialog dispatch, and the FLI intro blit are
// byte-identical to engine.c, so the all-C vs full-RUST PPM diff is empty over
// the 1201-frame oracle.  Integer arithmetic mirrors C's int-promotion and
// u16 wraparound exactly.  The C debug fprintf logs are dropped -- stderr-only,
// no PPM impact (matching the clean acc / hra_step port style).
// ---------------------------------------------------------------------------

// engine_step_core -- the C `static int fl_first / fl_cnt` inside the
// DBG_FLIC dump block (state 21 FLI).  Debug-only (never runs in the parity
// harness, which does not set DBG_FLIC) but kept for a faithful port.
static mut FLIC_DBG_FIRST: c_int = 1;
static mut FLIC_DBG_CNT: c_long = 0;

/// cc_load_anim -- LOAD235.PAS.  Decode the anim sheet (draw_it) and carve the
/// 20x4 cell grid into anim[].  extern so engine_step_core() (state 0) calls it.
#[no_mangle]
pub unsafe extern "C" fn cc_load_anim() {
    let cfg = rd!(g_cfg);
    let anim_ptr = ptr::addr_of!(anim[0]) as *mut u8;
    unsafe {
        draw_it(cfg.anim_file.as_ptr() as *const c_char, 0, 0);
    }
    let mut ff: c_int = 0;
    while ff <= 3 {
        let mut f: c_int = 0;
        while f <= 19 {
            unsafe {
                getseg(
                    16 * f as c_uint,
                    ff as c_uint * 16,
                    16,
                    16,
                    (f + ff * 20) as c_uint,
                    anim_ptr,
                );
            }
            f += 1;
        }
        ff += 1;
    }
}

/// load_anim_def -- LOAD235.PAS.  anx[fm]:=fm*4 so process_all addresses each
/// object's 4 frames as anic + anx[obr].  extern so engine_step_core() (state 0)
/// calls it.
#[no_mangle]
pub unsafe extern "C" fn load_anim_def() {
    let mut fm: c_int = 0;
    while fm <= 255 {
        unsafe {
            ptr::addr_of_mut!(anx[fm as usize]).write((fm * 4) as c_ushort);
        }
        fm += 1;
    }
}

// NUL-terminated DAT block keys (the DAT reader treats `kluc` as a C string).
const GZAL_KEY: [c_char; 5] = [
    b'G' as c_char,
    b'Z' as c_char,
    b'A' as c_char,
    b'L' as c_char,
    0,
];
const GLIST_KEY: [c_char; 6] = [
    b'G' as c_char,
    b'L' as c_char,
    b'I' as c_char,
    b'S' as c_char,
    b'T' as c_char,
    0,
];

/// cc_load_pohyby -- PORTED (engine.c / engine_cc.rs).  Port of SI35.PAS
/// load_pohyby: decodes the GZAL character sheet (input_file='MAIN.DAT', a
/// 224x64 = 14x4 grid of 16x16 cells) via cc_draw_gif_block_dat, then getseg()
/// carves the sir_nums cells into ar[] at the exact (row, index) positions the
/// Pascal uses (rows 0/16/32/48, the +128/+160 column offsets).  extern so
/// engine_init() (engine.c) calls the one the build provides.
#[no_mangle]
pub unsafe extern "C" fn cc_load_pohyby() {
    // input_file -- the DAT resource file name ('MAIN.DAT'); read synchronously.
    let dat = ptr::addr_of!(g_input_file).cast::<c_char>();
    let ar_ptr = ptr::addr_of!(ar[0]) as *mut u8;
    let cx = rd!(resx);
    let cy = rd!(resy);
    unsafe {
        cc_draw_gif_block_dat(dat, GZAL_KEY.as_ptr() as *const c_char, 0, 0);
    }
    let mut f: c_int = 0;
    while f <= 11 {
        unsafe {
            getseg(f as c_uint * cx, 0, cx, cy, f as c_uint, ar_ptr);
        }
        f += 1;
    }
    let mut f: c_int = 0;
    while f <= 7 {
        unsafe {
            getseg(f as c_uint * cx, 16, cx, cy, (f + 12) as c_uint, ar_ptr);
        }
        unsafe {
            getseg(f as c_uint * cx, 32, cx, cy, (f + 20) as c_uint, ar_ptr);
        }
        unsafe {
            getseg(f as c_uint * cx, 48, cx, cy, (f + 28) as c_uint, ar_ptr);
        }
        f += 1;
    }
    let mut f: c_int = 0;
    while f <= 2 {
        unsafe {
            getseg(
                f as c_uint * cx + 128,
                16,
                cx,
                cy,
                (f + 36) as c_uint,
                ar_ptr,
            );
        }
        f += 1;
    }
    let mut f: c_int = 0;
    while f <= 3 {
        unsafe {
            getseg(
                f as c_uint * cx + 128,
                32,
                cx,
                cy,
                (f + 40) as c_uint,
                ar_ptr,
            );
        }
        f += 1;
    }
    let mut f: c_int = 0;
    while f <= 1 {
        unsafe {
            getseg(
                f as c_uint * cx + 128,
                48,
                cx,
                cy,
                (f + 44) as c_uint,
                ar_ptr,
            );
        }
        f += 1;
    }
    let mut f: c_int = 0;
    while f <= 3 {
        unsafe {
            getseg(
                f as c_uint * cx + 160,
                48,
                cx,
                cy,
                (f + 47) as c_uint,
                ar_ptr,
            );
        }
        f += 1;
    }
}

/// cc_load_frame -- PORTED (engine.c / engine_cc.rs).  Port of SI35.PAS
/// old_frame.init: clears the buffer, decodes the GLIST menu-box block
/// (input_file='MAIN.DAT') via cc_draw_gif_block_dat, reads the frame metadata
/// from pixels (0,0..3), then carves the 8 border tiles via getseg.  extern so
/// engine_init() (engine.c) calls the one the build provides.
#[no_mangle]
pub unsafe extern "C" fn cc_load_frame() {
    let dat = ptr::addr_of!(g_input_file).cast::<c_char>();
    let g_frame_ptr = ptr::addr_of!(g_frame[0]) as *mut u8;
    unsafe {
        cc_clear_bitmap();
    }
    unsafe {
        cc_draw_gif_block_dat(dat, GLIST_KEY.as_ptr() as *const c_char, 0, 0);
    }
    let sx = unsafe { cc_getpixel(0, 1) } as c_uint;
    let sy = unsafe { cc_getpixel(0, 2) } as c_uint;
    let fill = unsafe { cc_getpixel(0, 3) };
    wr!(g_frame_sx, sx);
    wr!(g_frame_sy, sy);
    wr!(g_frame_fill, fill);
    let mut f: c_int = 0;
    while f < FRAME_NUMS as c_int {
        unsafe {
            getseg(1 + f as c_uint * sx, 0, sx, sy, f as c_uint, g_frame_ptr);
        }
        f += 1;
    }
}

/// cc_load_texture -- LOAD235.PAS load_texture.  Decode the TEXTURA block and
/// carve the 19x10 tile grid into g_te[].  extern so engine_step_core()
/// (states 21/22) calls it.
#[no_mangle]
/// CHECKPOINT DUMP -- gated by DBG_CP env var. Saves video_buffer to
/// /tmp/cp/<tag>.bin so the state machine can be diffed between builds.
/// std-only harness hook (no env/fs under no_std) — inert there.
#[cfg(not(feature = "no_std"))]
unsafe fn cp_dump(tag: &str) {
    if std::env::var("DBG_CP").is_err() {
        return;
    }
    let mut vb = [0u8; 640 * 480];
    cc_dbg_video_buffer_dump(vb.as_mut_ptr());
    let path = format!("/tmp/cp/{}", tag);
    let _ = std::fs::write(&path, &vb);
}

#[cfg(feature = "no_std")]
unsafe fn cp_dump(_tag: &str) {}

/// cc_load_texture -- LOAD235.PAS load_texture.  Decode the TEXTURA block and
/// carve the 19x10 tile table into g_te[].
#[no_mangle]
pub unsafe extern "C" fn cc_load_texture() {
    let cfg = rd!(g_cfg);
    let resx_v = rd!(resx);
    let resy_v = rd!(resy);
    let g_te_ptr = ptr::addr_of_mut!(g_te[0]) as *mut u8;
    unsafe {
        draw_it(cfg.textura.as_ptr() as *const c_char, 0, 0);
    }
    // TEST-PROBE: dump video_buffer right after draw_it (before carve).
    // std-only harness hook (no fs under no_std).
    #[cfg(not(feature = "no_std"))]
    {
        let mut vb = [0u8; 640 * 480];
        unsafe {
            cc_dbg_video_buffer_dump(vb.as_mut_ptr());
        }
        let _ = std::fs::write("/tmp/probe_tex_r.bin", &vb);
    }
    let mut ff: c_int = 0;
    while ff <= 9 {
        let mut f: c_int = 0;
        while f <= 18 {
            unsafe {
                getseg(
                    resx_v * f as c_uint,
                    resy_v * ff as c_uint,
                    resx_v,
                    resy_v,
                    (f + ff * 19) as c_uint,
                    g_te_ptr,
                );
            }
            f += 1;
        }
        ff += 1;
    }
}

/// cc_load_veci -- LOAD235.PAS load_predmet.  Decode the GVECI object sheet and
/// carve the 16x16 cells into g_handle4[].  extern so engine_step_core()
/// (states 21/22) calls it.
#[no_mangle]
pub unsafe extern "C" fn cc_load_veci() {
    let cfg = rd!(g_cfg);
    let resx_v = rd!(resx);
    let resy_v = rd!(resy);
    let g_handle4_ptr = ptr::addr_of!(g_handle4[0]) as *mut u8;
    unsafe {
        draw_it(cfg.veci.as_ptr() as *const c_char, 0, 0);
    }
    let mut ff: c_int = 0;
    while ff <= 11 {
        let mut f: c_int = 0;
        while f <= 19 {
            unsafe {
                getseg(
                    resx_v * f as c_uint,
                    resy_v * ff as c_uint,
                    resx_v,
                    resy_v,
                    (f + ff * 20) as c_uint,
                    g_handle4_ptr,
                );
            }
            f += 1;
        }
        ff += 1;
    }
    let mut f: c_int = 0;
    while f <= 14 {
        unsafe {
            getseg(
                resx_v * f as c_uint,
                resy_v * 12,
                resx_v,
                resy_v,
                (f + 400) as c_uint,
                g_handle4_ptr,
            );
        }
        f += 1;
    }
}

/// render_flic_frame -- blit the decoded 8-bit FLI frame into the 640x480
/// framebuffer, 2x upscaled (the FLI is 320x200).  The palette is copied into
/// palx so the result matches the DAT palette.  Centered vertically.  extern so
/// the ported engine_step_core() (state 21) calls it.
#[no_mangle]
pub unsafe extern "C" fn render_flic_frame() {
    let img = flic_frame(ptr::addr_of!(g_flic));
    // DBG_FLIC_DIR / DBG_FLIC_DUMP frame+palette dumps — std-only harness
    // hooks (no env/fs under no_std).
    #[cfg(not(feature = "no_std"))]
    if let Some(dir) = std::env::var("DBG_FLIC_DIR").ok().filter(|s| !s.is_empty()) {
        use std::io::Write;
        let cur = unsafe { (*ptr::addr_of!(g_flic)).cur };
        let fn_ = format!("{}/cur_{}", dir, cur);
        if let Ok(mut f) = std::fs::File::create(&fn_) {
            let _ = f.write_all(unsafe {
                core::slice::from_raw_parts(
                    img,
                    flic_w(ptr::addr_of!(g_flic)) as usize * flic_h(ptr::addr_of!(g_flic)) as usize,
                )
            });
        }
    }
    let pal = flic_pal(ptr::addr_of!(g_flic));
    #[cfg(not(feature = "no_std"))]
    {
        use std::io::Write;
        if std::env::var("DBG_FLIC_DUMP")
            .ok()
            .filter(|s| !s.is_empty())
            .is_some()
        {
            let bytes = unsafe { core::slice::from_raw_parts(pal as *const u8, 768) };
            if let Ok(mut fp) = std::fs::File::create("/tmp/pal_rust.bin") {
                let _ = fp.write_all(bytes);
            }
        }
    }
    if img.is_null() || pal.is_null() {
        return;
    }
    let w = flic_w(ptr::addr_of!(g_flic));
    let h = flic_h(ptr::addr_of!(g_flic));
    if w <= 0 || h <= 0 {
        return;
    }

    // memset(frame_rgb, 0, sizeof(frame_rgb)) -- clear the whole framebuffer.
    ptr::addr_of_mut!(frame_rgb[0]).write_bytes(0, frame_rgb.len());

    const FBW: c_int = 640;
    const FBH: c_int = 480;
    let oy0: c_int = (FBH - h * 2) / 2; /* vertical centring */

    let mut y: c_int = 0;
    while y < h {
        let cy: c_int = oy0 + y * 2;
        let mut x: c_int = 0;
        while x < w {
            let idx = (y as isize) * (w as isize) + (x as isize);
            let img_val = unsafe { *img.add(idx as usize) };
            // t_palette c = pal[img_val];
            let c: TPalette = unsafe { *pal.add(img_val as usize) };
            let ox: c_int = x * 2;
            let p = |cy_i: c_int, ox_i: c_int| -> usize { ((cy_i * FBW + ox_i) * 3) as usize };
            frame_rgb[p(cy, ox) + 0] = c.r;
            frame_rgb[p(cy, ox) + 1] = c.v;
            frame_rgb[p(cy, ox) + 2] = c.b;
            frame_rgb[p(cy, ox + 1) + 0] = c.r;
            frame_rgb[p(cy, ox + 1) + 1] = c.v;
            frame_rgb[p(cy, ox + 1) + 2] = c.b;
            frame_rgb[p(cy + 1, ox) + 0] = c.r;
            frame_rgb[p(cy + 1, ox) + 1] = c.v;
            frame_rgb[p(cy + 1, ox) + 2] = c.b;
            frame_rgb[p(cy + 1, ox + 1) + 0] = c.r;
            frame_rgb[p(cy + 1, ox + 1) + 1] = c.v;
            frame_rgb[p(cy + 1, ox + 1) + 2] = c.b;
            x += 1;
        }
        y += 1;
    }
}

/// play_ani -- LOAD235.PAS.  Load the level's intro FLI/FLC block (dat_load_array)
/// via mov_string("<FLIBLOCK>,<SND>"), initialise the decoder (flic_init), and
/// set g_flic_playing=1.  extern so the ported cc_game_reset() (state 21 load
/// block) calls it.
#[no_mangle]
pub unsafe extern "C" fn play_ani(s: *const c_char) {
    let mut fli_name: [c_char; 32] = [0 as c_char; 32];
    let mut sound: [c_char; 32] = [0 as c_char; 32];
    let mut poradie: c_ushort = 1;

    // guard: like the Pascal `length(vstup)>0 and fli_abile`.
    let cfg = rd!(g_cfg);
    if cfg.fli_abile == 0 || s.is_null() || unsafe { *s == 0 } {
        wr!(g_flic_playing, 0);
        return;
    }

    // mov_string splits "<FLIBLOCK>,<SND>" -> fli_name / sound.
    unsafe {
        mov_string(s, fli_name.as_mut_ptr(), 32, &mut poradie);
    }
    unsafe {
        mov_string(s, sound.as_mut_ptr(), 32, &mut poradie);
    }
    if unsafe { *ptr::addr_of!(fli_name[0]) } == 0 {
        wr!(g_flic_playing, 0);
        return;
    }
    // Siriel prefixes password-protected / locked block names with '>'.  The
    // DAT block itself is keyed 'AI1' (not '>AI1'), so strip the marker before
    // the lookup -- the same convention load_palette_block() uses (datx.c).
    if unsafe { *ptr::addr_of!(fli_name[0]) } == (b'>' as c_char) {
        let len = unsafe { core::ffi::CStr::from_ptr(fli_name.as_ptr()) }
            .to_bytes()
            .len() as usize;
        // memmove(&fli_name[0], &fli_name[1], strlen(fli_name))
        unsafe {
            core::ptr::copy(fli_name.as_ptr().add(1), fli_name.as_mut_ptr(), len);
        }
    }

    // Load the FLI block from the game DAT (e.g. "AI1" from CAULDRON.DAT).
    let n = unsafe {
        dat_load_array(
            rd!(g_level_dat),
            fli_name.as_ptr() as *const c_char,
            ptr::addr_of_mut!(g_flic_block[0]) as *mut u8,
            (640 * 1024) as c_int,
        )
    };
    if n <= 0 {
        wr!(g_flic_playing, 0);
        return;
    }

    // The 2nd mov_string token is the intro's sound block (Z-prefix).  Siriel
    // prefixes locked block names with '>'; strip it before the lookup (same
    // convention as fli_name above) and play the block by name.
    if unsafe { *ptr::addr_of!(sound[0]) } == (b'>' as c_char) {
        let len = unsafe { core::ffi::CStr::from_ptr(sound.as_ptr()) }
            .to_bytes()
            .len() as usize;
        unsafe {
            core::ptr::copy(sound.as_ptr().add(1), sound.as_mut_ptr(), len);
        }
    }
    if unsafe { *ptr::addr_of!(sound[0]) } != 0 {
        unsafe {
            reload_sound(
                3,
                cfg.zvukovy_subor.as_ptr() as *const c_char,
                sound.as_ptr() as *const c_char,
            );
        }
        unsafe {
            pust(3);
        }
    }
    // (Re)initialise the decoder.
    unsafe {
        flic_done(ptr::addr_of_mut!(g_flic));
    }
    let init_ok: c_int = unsafe {
        flic_init(
            ptr::addr_of_mut!(g_flic),
            ptr::addr_of!(g_flic_block[0]) as *const u8,
            n,
        )
    };
    if init_ok == 0 {
        wr!(g_flic_playing, 1);
        wr!(g_flic_done, 0);
    } else {
        wr!(g_flic_playing, 0);
    }
}

/// cc_game_reset -- hra_init(): reset gameplay flags, re-apply START, install
/// sipka_limit bounds + per-stav movx/movy/mova.  extern so the ported
/// engine_step_core() (state 21/22 load block) calls it.
#[no_mangle]
pub unsafe extern "C" fn cc_game_reset() {
    let cfg = rd!(g_cfg);
    wr!(g_the_koniec, 0);
    wr!(g_restart, 0);
    wr!(g_sace, 0);
    wr!(arc_done_flag, 0);
    wr!(maze_done_flag, 0);
    wr!(acc_init_flag, 0);
    wr!(acc_done_flag, 0);
    wr!(acc_last, 0);
    wr!(acc_painted, 0); /* state 22: repaint next time */
    wr!(quit_pending_flag, 0);
    wr!(help_pending_flag, 0);
    wr!(inv_pending_flag, 0);
    wr!(anim_count, 0);
    wr!(bloing, 0);
    wr!(anic, 0); /* anx[] is constant */
    wr!(rollup, 0);
    wr!(rolldown, 0);
    wr!(same, 0);
    wr!(oldkey, 0);
    wr!(oldpol, 0);
    wr!(lifting, 0);
    wr!(use_lift, 0);
    wr!(zivoty, 3);
    wr!(pom, 0);
    wr!(score, 0);
    wr!(basic_score, rd!(score)); /* GAME.INC: basic_score:=score */
    // GAME.INC: sprava:=levely^.lev[old_level].meno -- the objective line is
    // the current level name; st.meno (set by load_level_map above) carries it,
    // so copy it (stripping a password-protection leading '>').
    {
        let stg = rd!(st);
        let p: *const c_char = stg.meno.as_ptr() as *const c_char;
        let poff: usize = if unsafe { *p } == (b'>' as c_char) {
            1
        } else {
            0
        };
        let src = unsafe { p.add(poff) };
        let dst = ptr::addr_of_mut!(sprava[0]);
        let mut i = 0usize;
        while i < 31 {
            let ch = *src.add(i);
            dst.add(i).write(ch as u8);
            if ch == 0 {
                break;
            }
            i += 1;
        }
        while i < 32 {
            dst.add(i).write(0);
            i += 1;
        }
    }
    // NOTE: `completer` is intentionally NOT reset here.
    wr!(ok, 0);
    wr!(win_now_flag, 0);
    wr!(k, 0);
    wr!(g_auto_key_pending, 0);
    wr!(poloha, 0);
    wr!(pad_pol, 0); /* GAME.INC:444 hra_init resets padak */
    wr!(padak_pose, 0); /* parachute closed */
    // re-apply the START position
    wr!(si_x, rd!(startx));
    wr!(si_y, rd!(starty));
    wr!(si_oldx, rd!(startx));
    wr!(si_oldy, rd!(starty));
    // SI35.PAS:780 sipka_limit(8,9,612,398,4,use_joystick,5,0,0,1,1)
    sipka_limit(
        8,
        9,
        612,
        398,
        4,
        if cfg.use_joystick != 0 { 1 } else { 0 },
        5,
        0,
        0,
        1,
        1,
    );
    // Per-level GRAVITY/SMARTJUMP (load_level_map fills g_cfg from the
    // [GRAVITY]/[SMARTJUMP] options); 0 gravity means "unset" -> arcade 20.
    wr!(gravity, if cfg.gravity != 0 { cfg.gravity } else { 20 });
    wr!(rolling, 30);
    wr!(smart_jump, cfg.smart_jump);
    wr!(wait_point, 0);
    // hra_init per-stav movement params (2,3 / 4,5); stav 1 keeps 0
    wr!(movx, 0);
    wr!(movy, 0);
    wr!(mova, 0);
    match rd!(st).stav {
        2 | 3 => {
            wr!(movx, 6);
            wr!(movy, 12);
            wr!(mova, 8);
        }
        4 | 5 => {
            wr!(movx, 6);
            wr!(movy, 6);
            wr!(mova, 0);
        }
        _ => {}
    }
    // GAME.INC maze_init (stav 2,3,4,5): allocate + clear the discovery map
    // g_bl (the ^bludisko `bl`) and reveal the avatar's starting-cell window.
    wr!(
        maze_bl_active,
        if rd!(st).stav == 2 || rd!(st).stav == 3 || rd!(st).stav == 4 || rd!(st).stav == 5 {
            1
        } else {
            0
        }
    );
    {
        let gbl: &mut [[u8; 27]; 40] = unsafe { &mut *ptr::addr_of_mut!(g_bl) };
        let mut f: c_int = 0;
        while f <= MIE_X as c_int {
            let mut ff: c_int = 0;
            while ff <= MIE_Y as c_int {
                gbl[f as usize][ff as usize] = 0;
                ff += 1;
            }
            f += 1;
        }
    }
    // GAME.INC hra_init: object-visibility seed.  Arcade / top-view modes
    // (stav 1,3,5) show every object unconditionally; maze / dark modes
    // (stav 2,4) hide them all here and let check_visible() re-enable each.
    {
        let mut f: c_ushort = 1;
        while f <= rd!(g_nahrane_veci) {
            unsafe {
                ptr::addr_of_mut!(g_vec[f as usize].visible).write(
                    if rd!(st).stav == 2 || rd!(st).stav == 4 {
                        0
                    } else {
                        1
                    },
                );
            }
            f += 1;
        }
    }
    if rd!(maze_bl_active) != 0 {
        unsafe {
            aktivuj_texturu();
        }
    } /* reveal START */
    // GAME.INC hra_init:474  play_ani(flik_start);  +  [SNDSTART] level-start
    // sound (reload_sound(5,zvukovy_subor,snd_start); pust(5)).
    if cfg.snd_start[0] != 0 {
        unsafe {
            reload_sound(
                5,
                cfg.zvukovy_subor.as_ptr() as *const c_char,
                cfg.snd_start.as_ptr() as *const c_char,
            );
        }
        unsafe {
            pust(5);
        }
    }
    unsafe {
        play_ani(cfg.flik_start.as_ptr() as *const c_char);
    }
}

/// cc_hra_step -- GAME.INC hra_step: run exactly one game frame (feeds this
/// step's key to hra_step_local).  extern so engine_step_core() (state 21)
/// calls it.
#[no_mangle]
pub unsafe extern "C" fn cc_hra_step() {
    wr!(g_auto_key_pending, rd!(g_step_key)); /* feed this step's pending key */
    unsafe {
        hra_step_local();
    }
    wr!(g_step_key, 0); /* the key was consumed */
}

/// cc_hra_final -- GAME.INC hra_final: mark the loop done.  extern so the
/// ported engine_step_core() (states 21/23) calls it.
#[no_mangle]
pub unsafe extern "C" fn cc_hra_final() {
    let _ = rd!(g_sace);
    wr!(hra_playing, 0);
}

// ---- debug sprite-table probes (read-only, ported from engine.c) --------
// build/verify_sprites.c calls these to prove the sprite loader carved real
// (non-blank) tile data.  Pure read-only probes over ar[] / anim[]: they
// touch NO engine-internal statics and have no gameplay side effects.  ar[]
// is reached via cc_ar() (engine.c), anim[] via the static above.

/// cc_ar_cell_nonbg -- non-zero byte count in the 16x16 ar[] cell (0..256; -1 out of range).
#[no_mangle]
pub unsafe extern "C" fn cc_ar_cell_nonbg(cell: c_int) -> c_int {
    let cell = cell as usize;
    if cell >= SIR_NUMS {
        return -1;
    }
    let base = unsafe { cc_ar() }.add(cell * 256);
    let mut n: c_int = 0;
    for i in 0..256 {
        if unsafe { *base.add(i) } != 0 {
            n += 1;
        }
    }
    n
}

/// cc_ar_nonbg_total -- total non-zero byte count across the whole ar[] table.
#[no_mangle]
pub unsafe extern "C" fn cc_ar_nonbg_total() -> c_int {
    let base = unsafe { cc_ar() };
    let mut n: c_int = 0;
    for i in 0..(SIR_NUMS * 256) {
        if unsafe { *base.add(i) } != 0 {
            n += 1;
        }
    }
    n
}

/// cc_ar_cell_ptr -- pointer to the 16x16 bytes of ar[] cell (NULL if bad).
#[no_mangle]
pub unsafe extern "C" fn cc_ar_cell_ptr(cell: c_int) -> *mut u8 {
    let cell = cell as usize;
    if cell >= SIR_NUMS {
        return core::ptr::null_mut();
    }
    unsafe { cc_ar() }.add(cell * 256)
}

/// cc_anim_cell_nonbg -- non-zero byte count in the 16x16 anim[] cell (0..256; -1 out of range).
#[no_mangle]
pub unsafe extern "C" fn cc_anim_cell_nonbg(cell: c_int) -> c_int {
    let cell = cell as usize;
    if cell >= ANIM_NUMS {
        return -1;
    }
    let base = ptr::addr_of!(anim[0]).add(cell * 256);
    let mut n: c_int = 0;
    for i in 0..256 {
        if unsafe { *base.add(i) } != 0 {
            n += 1;
        }
    }
    n
}

/// cc_anim_nonbg_total -- total non-zero byte count across the whole anim[] table.
#[no_mangle]
pub unsafe extern "C" fn cc_anim_nonbg_total() -> c_int {
    let base = ptr::addr_of!(anim[0]);
    let mut n: c_int = 0;
    for i in 0..(ANIM_NUMS * 256) {
        if unsafe { *base.add(i) } != 0 {
            n += 1;
        }
    }
    n
}

// =====================================================================
// TEST HOOKS: render-gap / state probes (ported from engine.c --
// cc_dbg_* slice).  Pure read-only dumps of flat engine statics (or simple
// state writes) -- no engine-internal function calls, no gameplay side
// effects, so they split cleanly.  The parity harness (siriel-rust/src/main.rs)
// diffs the gte / palx / rg / maze probe buffers these fill, so full-RUST
// exercises the Rust copies and all-C the engine.c copies -- byte-identical
// is the contract.  rd! / wr! read / write the C-owned extern statics.
// =====================================================================

/// cc_dbg_dump_vec -- TEST HOOK: dump all objects (index, name, x, y, funk,
/// take, mie) for the natural-playback harness so it can navigate the avatar
/// to each object.  Mirrors engine.c verbatim (fprintf to stderr).  %s prints
/// up to the first NUL, so mirror that exactly.
#[no_mangle]
pub unsafe extern "C" fn cc_dbg_dump_vec() {
    let level = rd!(g_old_level);
    let nahn = rd!(g_nahrane_veci);
    let room = rd!(g_miestnost);
    eprintln!("[DBG-VEC] level={} n={} mie={}", level, nahn, room);
    let gv: &[TPredmet; 201] = unsafe { &*ptr::addr_of!(g_vec) };
    let mut f: usize = 1;
    while f <= nahn as usize {
        let o = &gv[f];
        let end = o.c.iter().position(|&b| b == 0).unwrap_or(o.c.len());
        let s = core::str::from_utf8(&o.c[..end]).unwrap_or("");
        eprintln!(
            "[DBG-VEC]   [{:02}] men='{}' x={} y={} funk={} take={} mie={} c3='{}'",
            f, s, o.x, o.y, o.funk, o.take, o.mie, o.c[3] as char
        );
        f += 1;
    }
}

/// cc_dbg_reload_level -- TEST HOOK: force state-21 to reload g_old_level's
/// data on the next step (resets the level_loaded_for guard).
#[no_mangle]
pub unsafe extern "C" fn cc_dbg_reload_level() {
    wr!(level_loaded_for, 0);
}

/// cc_dbg_set_state -- TEST HOOK: force the run-loop es_state so a test
/// harness can jump straight to a given phase (e.g. 21 = gameplay).  Mirrors
/// engine.c: es_state = (unsigned char)s  (low byte, zero-extended).
#[no_mangle]
pub unsafe extern "C" fn cc_dbg_set_state(s: c_int) {
    wr!(es_state, (s & 0xff) as c_int);
}

/// cc_dbg_g_te_dump -- TEST HOOK: copy the ^te tile table (NUM_TILES*256
/// bytes) into `out` for all-C vs full-RUST diffing.  g_te is NOT covered by
/// the 24/24 logical-global dump oracle.
#[no_mangle]
pub unsafe extern "C" fn cc_dbg_g_te_dump(out: *mut u8) {
    unsafe {
        ptr::copy_nonoverlapping(ptr::addr_of!(g_te[0]) as *const u8, out, NUM_TILES * 256);
    }
}

/// cc_dbg_palx_dump -- TEST HOOK: copy the whole 256-entry t_palette (768
/// bytes) out for all-C vs full-RUST diffing (load235 render-gap oracle).
/// frame_rgb is fb_expand() = palx[video_buffer[i]], so a PPM divergence with
/// matching video_buffer points at palx -- this dumps it to confirm.
#[no_mangle]
pub unsafe extern "C" fn cc_dbg_palx_dump(out: *mut u8) {
    let nz: usize = core::slice::from_raw_parts(ptr::addr_of!(palx[0]) as *const u8, 256 * 3)
        .iter()
        .filter(|&&b| b != 0)
        .count();
    static mut LAST_NZ: isize = -1;
    unsafe {
        if nz as isize != LAST_NZ {
            eprintln!("[PALXPROBE] non_zero={nz} (last={})", LAST_NZ);
            LAST_NZ = nz as isize;
        }
    }
    let addr: usize = ptr::addr_of!(palx[0]) as usize;
    eprintln!("[PALX-DUMP] addr={:#x} non_zero={nz}", addr);
    unsafe {
        ptr::copy_nonoverlapping(ptr::addr_of!(palx[0]) as *const u8, out, 256 * 3);
    }
}

/// cc_dbg_render_globals_dump -- TEST HOOK: copy the render-position globals
/// the engine reads to place the avatar + camera onto the 640x480 screen, so
/// the render-gap probe can tell whether the scene shift comes from the player
/// position (si_x/si_y), the START position (startx/starty), the pose/camera
/// (poloha) or the level index.  Layout (little-endian):
///   si_x u16, si_y u16, si_oldx u16, si_oldy u16,   (8 B)
///   startx u16, starty u16,                         (4 B)
///   poloha u8,                                      (1 B)
///   g_old_level u16, g_miestnost u16, g_nahrane_veci u16  (6 B)
/// Total 19 B, then step_count/es_state (long x2) at +21 and FLI gating at +37.
#[no_mangle]
pub unsafe extern "C" fn cc_dbg_render_globals_dump(out: *mut u8) {
    // NOTE: `out` is a raw `*mut u8` (the probe buffer is a `[u8; N]` array,
    // align 1).  Casting it to `*mut c_ushort` and dereferencing is UB when
    // `out` lands on an odd offset -- which the stack layout sometimes does
    // (that surfaced as a "misaligned pointer dereference" abort during the
    // cc_load_frame revert test).  Use `write_unaligned` for every u16 store.
    let p16 = out as *mut c_ushort;
    unsafe {
        ptr::write_unaligned(p16.add(0), rd!(si_x));
        ptr::write_unaligned(p16.add(1), rd!(si_y));
        ptr::write_unaligned(p16.add(2), rd!(si_oldx));
        ptr::write_unaligned(p16.add(3), rd!(si_oldy));
        ptr::write_unaligned(p16.add(4), rd!(startx));
        ptr::write_unaligned(p16.add(5), rd!(starty));
        *out.add(8) = rd!(poloha);
        ptr::write_unaligned(p16.add(6), rd!(g_old_level) as c_ushort);
        ptr::write_unaligned(p16.add(7), rd!(g_miestnost));
        ptr::write_unaligned(p16.add(8), rd!(g_nahrane_veci));
        *out.add(19) = rd!(g_inusable); /* floor threshold (option 47) */
        *out.add(20) = rd!(g_invisible); /* invisible threshold */
        /* TEST-PROBE: step_count + es_state let the dump oracle correlate the
        driver step number with the print_texture() pt_call numbering.
        C copy: `long *pl = (long *)(out + 21); pl[0]=step_count; pl[1]=es_state;`.
        `out + 21` is BYTE arithmetic (out is `unsigned char *`), so the longs
        land at out+21 / out+29 -- NOT at out+168/out+176 (which is what
        `(*mut c_long).add(21)` would stride).  The longs start on an
        unaligned offset, so we must NOT dereference an aligned `*mut c_long`
        there (arm64 aligned load faults -- that was the original crash); we
        copy the little-endian bytes from aligned stack locals instead, which
        reproduces the C byte layout exactly. */
        let sc: c_long = rd!(step_count);
        let es: c_long = rd!(es_state) as c_long;
        unsafe {
            ptr::copy_nonoverlapping(&sc as *const c_long as *const u8, out.add(21), 8);
            ptr::copy_nonoverlapping(&es as *const c_long as *const u8, out.add(29), 8);
        }
        /* TEST-PROBE: FLI intro gating.  g_flic_playing / g_flic_done latch the
        level-intro decode so full-RUST vs all-C can pin the intro boundary. */
        *out.add(37) = rd!(g_flic_playing) as u8;
        *out.add(38) = rd!(g_flic_done) as u8;
    }
}

/// cc_dbg_maze_dump -- TEST HOOK: copy maze_bl_active (1 B) + the discovery
/// map g_bl (MIE_X+2 x MIE_Y+1 = 40x27 = 1080 B) out for all-C vs full-RUST
/// diffing.  In the maze branch print_texture() draws ONLY cells with
/// g_bl[f][ff], so an all-zero g_bl renders a black screen until the avatar's
/// fog-of-war reveals cells.
#[no_mangle]
pub unsafe extern "C" fn cc_dbg_maze_dump(out: *mut u8) {
    unsafe {
        *out = rd!(maze_bl_active) as u8;
    }
    unsafe {
        ptr::copy_nonoverlapping(ptr::addr_of!(g_bl[0][0]) as *const u8, out.add(1), 40 * 27);
    }
}

// REVERT-TEST PROBE -- dump ar[] (character-sprite table) + g_frame
// (GLIST border tiles) so the cc_load_pohyby / cc_load_frame port can be
// diffed all-C vs full-RUST byte-for-byte.
#[no_mangle]
pub unsafe extern "C" fn cc_dbg_ar_dump(out: *mut u8) {
    unsafe {
        ptr::copy_nonoverlapping(ptr::addr_of!(ar[0]) as *const u8, out, 52 * 256);
    }
}
#[no_mangle]
pub unsafe extern "C" fn cc_dbg_g_frame_dump(out: *mut u8) {
    unsafe {
        *out = rd!(g_frame_sx) as u8;
        *out.add(1) = rd!(g_frame_sy) as u8;
        *out.add(2) = rd!(g_frame_fill) as u8;
        ptr::copy_nonoverlapping(ptr::addr_of!(g_frame[0]) as *const u8, out.add(3), 8 * 256);
    }
}

/// cc_dbg_video_buffer_dump -- TEST HOOK: copy the ENTIRE 8-bit back buffer
/// (video_buffer, VBUFSZ = FBW*FBH bytes) into `out` for all-C vs full-RUST
/// diffing.  The render pipeline (fb_expand/palx/blitters) is byte-identical in
/// every build, so any difference in the dumped video_buffer is a divergence in
/// the *input* the engine blits (st.mie / g_te / positions).  Used by the
/// load235 render-gap probe. The dump reads the
/// SAME C video_buffer symbol engine.c / engine_cc.c write, so it observes the
/// identical storage both builds share.
#[no_mangle]
pub unsafe extern "C" fn cc_dbg_video_buffer_dump(out: *mut u8) {
    unsafe {
        ptr::copy_nonoverlapping(
            ptr::addr_of!(video_buffer[0]) as *const u8,
            out,
            VB_W * VB_H,
        );
    }
}

// ---- query helpers for the state machine --------------------------------
// Single-line flag reads the ported state machine dispatches on.

/// cc_arc_done -- the level-arc coordinator flag.
#[no_mangle]
pub unsafe extern "C" fn cc_arc_done() -> c_int {
    rd!(arc_done_flag)
}

/// cc_maze_done -- the maze coordinator flag.
#[no_mangle]
pub unsafe extern "C" fn cc_maze_done() -> c_int {
    rd!(maze_done_flag)
}

/// cc_the_koniec -- the level-won coordinator flag.
#[no_mangle]
pub unsafe extern "C" fn cc_the_koniec() -> c_int {
    rd!(g_the_koniec)
}

/// cc_restart -- the game-restart coordinator flag.
#[no_mangle]
pub unsafe extern "C" fn cc_restart() -> c_int {
    rd!(g_restart)
}

/// cc_acc_init_flag -- the level-complete coordinator flag.
/// PORTED (engine_cc.c: `return acc_init_flag`).  Defined here rather than
/// `extern` because engine.c only *declares* it extern and the all-C copy
/// (engine_cc.c) is dropped in the full-RUST build.
#[no_mangle]
pub unsafe extern "C" fn cc_acc_init_flag() -> c_int {
    rd!(acc_init_flag)
}

/// cc_win_now -- TEST HOOK: arm the level-win coordinator.  A test harness
/// calls this after reaching gameplay to force the level-complete dialog
/// (state 22).
#[no_mangle]
pub unsafe extern "C" fn cc_win_now() {
    wr!(win_now_flag, 1);
}

/// cc_cfg_present -- PORTED FROM engine.c. TEST HOOK: report whether
/// SIRIEL3.CFG was found & read (g_cfg.cfg_present).  A single-line flat-global
/// read; the all-C copy in engine_cc.c and this #[no_mangle] copy are
/// byte-faithful.  g_cfg is the C-owned t_config replica (see below).
#[no_mangle]
pub unsafe extern "C" fn cc_cfg_present() -> c_int {
    rd!(g_cfg).cfg_present
}

/// cc_quit_pending / cc_help_pending / cc_inv_pending -- single-line flag reads
/// the ported state machine dispatches on (ESC / help / inventory).
#[no_mangle]
pub unsafe extern "C" fn cc_quit_pending() -> c_int {
    rd!(quit_pending_flag)
}

#[no_mangle]
pub unsafe extern "C" fn cc_help_pending() -> c_int {
    rd!(help_pending_flag)
}

#[no_mangle]
pub unsafe extern "C" fn cc_inv_pending() -> c_int {
    rd!(inv_pending_flag)
}

/// draw_state -- render the current level scene for every engine state.  extern
/// so the ported engine_step_core() (states 0/21) calls it.
#[no_mangle]
pub unsafe extern "C" fn draw_state(st_v: c_int, gen_v: c_uint) {
    let _ = gen_v;

    unsafe {
        fb_vfill(0);
    }
    // LOAD235.PAS redraw() paints the bottom-HUD decorative frame (stvorec2)
    // + the two scratch "lajna" help lines FIRST, before the playfield.
    if st_v == 21 || st_v == 23 {
        unsafe {
            cc_stvorec2(0, 416, 639, 62, 20, 0, 10);
        }
        {
            let mut f: c_int = 0;
            while f <= 250 {
                unsafe {
                    ptr::addr_of_mut!(lajna[f as usize]).write(1);
                }
                f += 1;
            }
            unsafe {
                help_line1();
            }
            let mut f: c_int = 0;
            while f <= 250 {
                unsafe {
                    ptr::addr_of_mut!(lajna[f as usize]).write(197);
                }
                f += 1;
            }
            unsafe {
                help_line2();
            }
        }
    }
    unsafe {
        print_texture();
    }
    unsafe {
        cc_print_predmet2();
    }
    // The panak avatar is blitted on top of the freshly rendered scene
    // (state 21 gameplay only), then the parachute overlay, then the bottom HUD
    // bar -- exactly as LOAD235.PAS redraw() does, so each layer sits on top.
    if st_v == 21 || st_v == 23 {
        unsafe {
            draw_panak();
        }
        unsafe {
            draw_padak();
        }
        unsafe {
            draw_hud();
        }
    }
    unsafe {
        fb_expand();
    }
}

// ---------------------------------------------------------------------------
// ENGINE-CONTROL CORES (ported from engine.c).
//
// The FPC-named entry-point shims in engine.c (engine_init / engine_press_key
// / engine_set_clock / engine_buffer / engine_generation / engine_state /
// engine_shutdown) forward to these plain-named cores.  engine_last_key is
// plain-named (menu.c calls it directly).  engine_step forwards to
// engine_step_core() (above).  Bodies mirror engine.c verbatim.
// ---------------------------------------------------------------------------

/// engine_init_core -- the SI35.PAS engine_init startup slice.  Faithful port
/// of the engine.c body: allocate the levely^ table, load the REAL palette,
/// parse SIRIEL3.CFG, set the FMOD font, carve the GZAL sheet + GLIST frame,
/// clear + expand the buffer, reset the run-loop counters, honour
/// SIRIEL_AUTO_RUN, and open the audio device.
#[no_mangle]
pub unsafe extern "C" fn engine_init_core() {
    // new(levely) -- allocate the levely^ table BEFORE load_basic_config
    // (do_fatal_restart / state 0 writes into it).  calloc(1, sizeof(t_levels)).
    let layout = core::alloc::Layout::array::<t_levels>(1).expect("t_levels layout");
    if rd!(g_levely).is_null() {
        let p = unsafe { alloc_zeroed(layout) } as *mut t_levels;
        if !p.is_null() {
            wr!(g_levely, p);
        }
    }
    load_real_palette();
    // read SIRIEL3.CFG line by line, feed each line to setup()
    unsafe {
        load_config();
    }
    // set_font("FMOD") -- 8x16 font; must be a NUL-terminated C string.
    unsafe {
        set_font(b"FMOD\0".as_ptr() as *const c_char);
    }
    cc_load_pohyby();
    cc_load_frame();
    fb_vfill(0);
    fb_expand();
    wr!(es_state, 0);
    wr!(es_selector, 0);
    wr!(gen, 0);
    wr!(step_in_state, 0);
    wr!(done_levels, 0);
    wr!(menu_visits, 0);
    wr!(pending_key, 0);
    // Standalone-run mode? SIRIEL_AUTO_RUN=1 re-enables timer auto-advance.
    // (ar && atoi(ar) > 0) ? 1 : 0  -- getenv returns NULL when unset.  Faithful
    // atoi: skip whitespace, optional sign, leading decimal digits.
    // Standalone-run mode? SIRIEL_AUTO_RUN=1 re-enables timer auto-advance.
    // std-only harness hook — under no_std the engine never auto-runs from env.
    #[cfg(not(feature = "no_std"))]
    let auto_run: c_int = match std::env::var("SIRIEL_AUTO_RUN") {
        Ok(s) => {
            let b = s.as_bytes();
            let mut i = 0usize;
            let mut sign: i32 = 1;
            let mut val: i32 = 0;
            let mut digits = false;
            while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
                i += 1;
            }
            if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
                if b[i] == b'-' {
                    sign = -1;
                }
                i += 1;
            }
            while i < b.len() && b[i].is_ascii_digit() {
                val = val.wrapping_mul(10).wrapping_add((b[i] - b'0') as i32);
                i += 1;
                digits = true;
            }
            if digits && sign * val > 0 {
                1
            } else {
                0
            }
        }
        Err(_) => 0,
    };
    #[cfg(feature = "no_std")]
    let auto_run: c_int = 0;
    wr!(g_auto_run, auto_run);
    // open the audio device early (sound.c / sound.rs)
    unsafe {
        Initsbx();
    }
}

/// engine_press_key_core -- store the pending DOS key word (C owns the
/// keyboard).  Faithful port of the engine.c body.
#[no_mangle]
pub unsafe extern "C" fn engine_press_key_core(kword: c_ushort) {
    wr!(pending_key, kword);
}

/// engine_last_key -- return the DOS key word captured at the top of the
/// current engine_step (non-consuming; mirrors GAME.INC's kkey2).
#[no_mangle]
pub unsafe extern "C" fn engine_last_key() -> c_ushort {
    rd!(g_step_key)
}

/// engine_set_clock_core -- set the virtual clock.  Faithful port of the
/// engine.c body.
#[no_mangle]
pub unsafe extern "C" fn engine_set_clock_core(c: c_int) {
    wr!(clock_val, c);
}

/// engine_buffer_core -- return @FrameRGB[0].  Faithful port of the engine.c
/// body.
#[no_mangle]
pub unsafe extern "C" fn engine_buffer_core() -> *mut u8 {
    ptr::addr_of_mut!(frame_rgb[0]).cast()
}

/// engine_generation_core -- return the double-buffer generation index.  Faithful
/// port of the engine.c body.
#[no_mangle]
pub unsafe extern "C" fn engine_generation_core() -> c_int {
    rd!(gen) as c_int
}

/// engine_state_core -- return the run-loop state.  Faithful port of the
/// engine.c body.
#[no_mangle]
pub unsafe extern "C" fn engine_state_core() -> c_int {
    rd!(es_state) as c_int
}

/// engine_shutdown_core -- clear + expand the buffer.  Faithful port of the
/// engine.c body.
#[no_mangle]
pub unsafe extern "C" fn engine_shutdown_core() {
    fb_vfill(0);
    fb_expand();
}

// ---------------------------------------------------------------------------
// engine_step_core -- the run-loop state machine (SI35.PAS es_state).  This is
// the whole engine_step body split OUT of engine.c.
// The thin FPC-named engine_step() shim in engine.c just forwards to it, so
// host_engine.c keeps linking P$SIRIEL3_$$_ENGINE_STEP with NO changes.
// ---------------------------------------------------------------------------

/// engine_step_core -- the run-loop state machine body.  Faithful port of the
/// engine.c copy.  The C debug fprintf logs (DBG_FLIC / ENGINE_DEBUG grid dump)
/// are dropped -- stderr-only, no PPM impact.
#[no_mangle]
pub unsafe extern "C" fn engine_step_core() {
    // Capture this step's key from the host, then clear pending_key so a key
    // does not persist to the next step when the host stops feeding.
    let step_key: c_ushort = rd!(pending_key);
    wr!(pending_key, 0);
    wr!(g_step_key, step_key);

    // switch (es_state) -- ported as a match on the read state.  The match is
    // wrapped in a labeled block so the C `break` (state 21, FLI-skip path) can
    // exit the switch, matching the C control flow exactly.
    let st_v: c_int = rd!(es_state);
    'engine_switch: {
        match st_v {
            0 => {
                /* boot: run heavy setup once, then go to the intro menu. */
                if rd!(boot_done) == 0 {
                    unsafe {
                        load_basic_config();
                    } /* sets g_level_dat */
                    // Load the sound table / decode every block NOW that the DAT
                    // CONFIG has been parsed.
                    unsafe {
                        LoadSounds();
                    }
                    // Load the animation sprite sheet (GANIM from g_level_dat).
                    unsafe {
                        cc_load_anim();
                    }
                    // load_anim_def: populate the per-object anim-cell base.
                    unsafe {
                        load_anim_def();
                    }
                    wr!(boot_done, 1);
                }
                unsafe {
                    draw_state(0, rd!(gen));
                }
                wr!(gen, rd!(gen) + 1);
                wr!(es_state, 10);
                wr!(step_in_state, 0);
            }

            10 => {
                /* intro-menu entry: paint the REAL menu + nav. */
                unsafe {
                    show_intro_page();
                }
                unsafe {
                    choice_init();
                }
                // SI35.PAS main loop: on (re)displaying the intro menu play the
                // intro sound: reload_sound(5,zvukovy_subor,snd_intro); pust(5).
                let cfg = rd!(g_cfg);
                if cfg.snd_intro[0] != 0 {
                    unsafe {
                        reload_sound(
                            5,
                            cfg.zvukovy_subor.as_ptr() as *const c_char,
                            cfg.snd_intro.as_ptr() as *const c_char,
                        );
                    }
                    unsafe {
                        pust(5);
                    }
                }
                wr!(gen, rd!(gen) + 1);
                wr!(es_state, 11);
                wr!(step_in_state, 0);
            }

            11 => {
                /* intro-menu tick: one choice step per step. */
                // auto-run: after the menu idles, commit the current item.
                if rd!(g_auto_run) != 0 && unsafe { menu_ch_done() } == 0 && rd!(step_in_state) >= 3
                {
                    wr!(
                        g_step_key,
                        if rd!(done_levels) >= 2 {
                            0x1071
                        } else {
                            0x1c0d
                        }
                    );
                }
                unsafe {
                    choice_step();
                }
                wr!(gen, rd!(gen) + 1);
                if unsafe { menu_ch_done() } != 0 {
                    let sel: u8 = unsafe { choice_result() };
                    let sel_key: c_ushort = unsafe { menu_item_key(sel as c_int) };
                    if sel == 0 || sel_key == 0x1071 {
                        wr!(es_selector, 0);
                        wr!(es_state, 9); /* ESC / Quit */
                    } else if sel_key == 0x2064 && rd!(g_num_disks) > 1 {
                        wr!(es_state, 0); /* DATADISK -> boot */
                    } else {
                        match sel_key {
                            0x2267 => {
                                wr!(es_selector, 1);
                                wr!(es_state, 12);
                            } /* Game */
                            0x1769 => {
                                wr!(es_selector, 2);
                                unsafe { info_ret_set(10) };
                                wr!(es_state, 40);
                            } /* Info */
                            0x2368 => {
                                wr!(es_selector, 3);
                                wr!(es_state, 41);
                            } /* Hi-scores */
                            _ => {
                                wr!(es_selector, sel as c_int);
                                wr!(es_state, 12);
                            }
                        }
                    }
                    // choice_step() no-ops while ch_done is set; the committed flag
                    // self-clears on the next tick.  pending_key is cleared so the
                    // committed Enter is consumed exactly once.
                    wr!(pending_key, 0);
                    wr!(step_in_state, 0);
                }
            }

            12 => {
                /* level selector -- port of SI35.PAS state 12. */
                // Fresh level selection: force the state-21 load block to reload
                // the level and replay its intro on every fresh selection.
                wr!(level_loaded_for, 0);
                // Auto-run hook: on a fresh selector, auto-choose level 1 then
                // commit (ENTER).  Uses the init-once flag rather than a static.
                if rd!(g_auto_run) != 0 && unsafe { select_level_done() } == 0 {
                    if unsafe { select_level_init_done() } == 0 {
                        wr!(g_step_key, 0x0000); /* no nav -- keep cursor at level 1 */
                    } else {
                        wr!(g_step_key, 0x1c0d); /* commit level 1 */
                    }
                }
                if unsafe { select_level_init_done() } == 0 {
                    unsafe {
                        select_level_init();
                    }
                }
                unsafe {
                    select_level_step();
                }
                if unsafe { select_level_done() } != 0 {
                    let r: u8 = unsafe { select_level_result() };
                    if r > 0 {
                        let mut pw: [c_char; 64] = [0 as c_char; 64];
                        // Detect a password-protected level before starting.
                        if unsafe { level_needs_password(r, pw.as_mut_ptr(), 64 as c_int) } != 0 {
                            unsafe {
                                password_reset();
                            } /* pw_init := false */
                            wr!(es_state, 24);
                        } else {
                            unsafe {
                                briefing_reset();
                            } /* briefing_started := false */
                            wr!(es_state, 30);
                        }
                    } else {
                        wr!(es_state, 10); /* Back / ESC -> intro menu */
                    }
                    unsafe {
                        select_level_reset();
                    }
                }
                unsafe {
                    cp_dump("s12_end");
                }
                wr!(step_in_state, 0);
            }

            24 => {
                /* password prompt -- port of SI35.PAS state 24. */
                if rd!(g_auto_run) != 0
                    && unsafe { password_done() } == 0
                    && rd!(step_in_state) >= 1
                {
                    wr!(g_step_key, 0x1c0d); /* auto-submit (wrong) -> selector */
                }
                if unsafe { password_init_done() } == 0 {
                    unsafe {
                        password_init();
                    }
                }
                unsafe {
                    password_step();
                }
                if unsafe { password_done() } != 0 {
                    // Capture pw_ok BEFORE password_reset(): Pascal resets only
                    // pw_init := false before the pw_ok check, so pw_ok stays valid.
                    let pw_ok_now: u8 = unsafe { password_ok() };
                    unsafe {
                        password_reset();
                    }
                    if pw_ok_now != 0 {
                        unsafe {
                            briefing_reset();
                        } /* briefing_started := false */
                        wr!(es_state, 30);
                    } else {
                        unsafe {
                            select_level_reset();
                        } /* sl_init := false */
                        wr!(es_state, 12);
                    }
                }
                wr!(step_in_state, 0);
            }

            30 => {
                /* objective dialog -- port of SI35.PAS state 30. */
                if rd!(g_auto_run) != 0
                    && unsafe { briefing_finished() } == 0
                    && rd!(step_in_state) >= 1
                {
                    wr!(g_step_key, 0x1c0d); /* auto-dismiss the objective */
                }
                if unsafe { briefing_init_done() } == 0 {
                    unsafe {
                        briefing_init();
                    }
                }
                unsafe {
                    briefing_step();
                }
                unsafe {
                    cp_dump("s30_after_init");
                }
                if unsafe { briefing_finished() } != 0 {
                    unsafe {
                        briefing_reset();
                    }
                    wr!(es_state, 21); /* -> gameplay */
                }
                unsafe {
                    cp_dump("s30_end");
                }
                wr!(step_in_state, 0);
            }

            40 => {
                /* info / help -- port of SI35.PAS state 40. */
                if rd!(g_auto_run) != 0
                    && unsafe { info_finished() } == 0
                    && rd!(step_in_state) >= 2
                {
                    wr!(g_step_key, 0x1c0d); /* auto-dismiss */
                }
                if unsafe { info_init_done() } == 0 {
                    unsafe {
                        info_init();
                    }
                }
                unsafe {
                    info_step();
                }
                if unsafe { info_finished() } != 0 {
                    unsafe {
                        info_reset();
                    }
                    wr!(es_state, unsafe { info_ret_get() });
                }
                wr!(step_in_state, 0);
            }

            41 => {
                /* hi-scores -- port of SI35.PAS state 41. */
                if rd!(g_auto_run) != 0
                    && unsafe { show_hi_score_done() } == 0
                    && rd!(step_in_state) >= 2
                {
                    wr!(g_step_key, 0x1c0d); /* auto-dismiss */
                }
                if unsafe { hi_score_init_done() } == 0 {
                    unsafe {
                        show_hi_score_init();
                    }
                }
                unsafe {
                    show_hi_score_step();
                }
                if unsafe { show_hi_score_done() } != 0 {
                    unsafe {
                        hi_score_reset();
                    }
                    wr!(es_state, 10);
                }
                wr!(step_in_state, 0);
            }

            13 => {
                /* quit confirmation -- port of SI35.PAS state 13. */
                if unsafe { quit_confirm_init_done() } == 0 {
                    unsafe {
                        quit_confirm_init();
                    }
                }
                unsafe {
                    quit_confirm_step();
                }
                if unsafe { quit_confirm_done() } != 0 {
                    let r: u8 = unsafe { quit_confirm_result() };
                    unsafe {
                        quit_confirm_reset();
                    }
                    // The ESC that opened this box set quit_pending_flag during
                    // state 21. It is now consumed by the quit dialog -- clear it,
                    // or the very next state-21 step would re-open the box.
                    wr!(quit_pending_flag, 0);
                    if r == 1 {
                        unsafe {
                            select_level_reset();
                        } /* sl_init := false */
                        wr!(es_state, 12);
                    } else {
                        wr!(es_state, 21); /* No/ESC -> continue game */
                    }
                }
                wr!(step_in_state, 0);
            }

            21 => {
                /* gameplay -- port of SI35.PAS state 21. */
                // Load g_old_level's block into vec^[] / st once, then carve the
                // te^ tile table + object sprites.  Reload only when g_old_level
                // changes (level_loaded_for guard).
                if rd!(g_old_level) as c_int != rd!(level_loaded_for) {
                    let gly = rd!(g_levely);
                    let sub_arr: Option<[c_char; 12]> = if !gly.is_null() {
                        let levels = unsafe { &*gly };
                        let ol = rd!(g_old_level) as usize;
                        if ol < 19 {
                            Some(levels.lev[ol].subor)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(subor) = sub_arr {
                        if !rd!(g_level_dat).is_null() {
                            unsafe {
                                load_level_map(rd!(g_level_dat), subor.as_ptr() as *const c_char);
                            }
                            unsafe {
                                cc_load_texture();
                            } /* carve te^ */
                            unsafe {
                                cc_load_veci();
                            } /* carve GVECI */
                            unsafe {
                                cp_dump("s21_after_load");
                            }
                            // GAME.INC hra_init: reset coordinator flags, re-apply
                            // START, install sipka_limit + maze_init.
                            unsafe {
                                cc_game_reset();
                            }
                            unsafe {
                                check_visible(1);
                            } /* gate visibility */
                            wr!(level_loaded_for, rd!(g_old_level) as c_int);
                        }
                    }
                }
                // FLI intro animation (LOAD235.PAS play_ani).  Show it (2x upscaled)
                // BEFORE gameplay; a key skips it.  A key-RELEASE word (bit 15 set)
                // must NOT skip the intro -- only a fresh PRESS (bit 15 clear).
                if rd!(g_flic_playing) != 0 {
                    let sk = rd!(g_step_key);
                    if sk != 0 && (sk & 0x8000) == 0 {
                        wr!(g_flic_done, 1);
                    }
                    if rd!(g_flic_done) == 0 {
                        unsafe {
                            if flic_step(ptr::addr_of_mut!(g_flic)) != 0 {
                                wr!(g_flic_done, 1);
                            }
                        }
                    }
                    // DBG_FLIC dump block (debug-only; never runs in parity).
                    if dbg_env_on("DBG_FLIC") && rd!(g_flic_done) == 0 {
                        unsafe {
                            let first = ptr::addr_of_mut!(FLIC_DBG_FIRST);
                            let cnt = ptr::addr_of_mut!(FLIC_DBG_CNT);
                            if first.read() != 0 {
                                first.write(0);
                                eprintln!("[FLIC] state21: intro PLAYING w={} h={} period={} frames={} (will 2x-upscale to {} x {})",
                                flic_w(ptr::addr_of!(g_flic)), flic_h(ptr::addr_of!(g_flic)),
                                rd!(g_flic).period, rd!(g_flic).frame_count, 640, 480);
                            }
                            let c = cnt.read();
                            if (c % 10) == 0 {
                                eprintln!(
                                    "[FLIC] state21: frame idx={}/{} steps={}",
                                    rd!(g_flic).cur,
                                    rd!(g_flic).frame_count,
                                    rd!(g_flic).steps
                                );
                            }
                            cnt.write(c + 1);
                        }
                    }
                    if rd!(g_flic_done) != 0 {
                        unsafe {
                            flic_done(ptr::addr_of_mut!(g_flic));
                        }
                        wr!(g_flic_playing, 0);
                        wr!(g_flic_done, 0);
                    } else {
                        unsafe {
                            render_flic_frame();
                        }
                    }
                    wr!(gen, rd!(gen) + 1);
                    wr!(step_in_state, rd!(step_in_state) + 1);
                    break 'engine_switch;
                }
                // ENGINE_DEBUG grid dump (debug-only; never runs in parity).
                // std-only harness hook (env/String/fs) — cfg-gated out whole.
                #[cfg(not(feature = "no_std"))]
                if std::env::var("ENGINE_DEBUG").is_ok() && std::env::var("DBG_DUMPED").is_err() {
                    unsafe {
                        std::env::set_var("DBG_DUMPED", "1");
                    }
                    let stg = rd!(st);
                    let mut line = String::new();
                    line.push_str("st.mie grid (rows=ff 0..26, cols=f 0..38):\n");
                    line.push_str("     ");
                    {
                        let mut f2: usize = 0;
                        while f2 <= MIE_X {
                            line.push((b'0' + (f2 % 10) as u8) as char);
                            f2 += 1;
                        }
                    }
                    line.push('\n');
                    {
                        let mut ff2: usize = 0;
                        while ff2 <= MIE_Y {
                            line.push_str(&format!("{:02}", ff2));
                            line.push_str(": ");
                            {
                                let mut f2: usize = 0;
                                while f2 <= MIE_X {
                                    let v = stg.mie[f2][ff2];
                                    let ch = if v == 0 {
                                        '.'
                                    } else if v < 10 {
                                        (b'0' + v) as char
                                    } else {
                                        (b'A' + (v - 10)) as char
                                    };
                                    line.push(ch);
                                    f2 += 1;
                                }
                            }
                            line.push('\n');
                            ff2 += 1;
                        }
                    }
                    if let Ok(mut f) = std::fs::File::create("/tmp/grid.txt") {
                        use std::io::Write;
                        let _ = f.write_all(line.as_bytes());
                    }
                    eprintln!("[DBG] START=({},{}) si=({},{}) po(88,88)={} po(88,92)={} po(92,96)={} po(92,110)={} g_inusable={}",
                    rd!(startx), rd!(starty), rd!(si_x), rd!(si_y),
                    unsafe { po(88, 88) }, unsafe { po(88, 92) },
                    unsafe { po(92, 96) }, unsafe { po(92, 110) }, rd!(g_inusable));
                }
                // SI35.PAS state 21: the arcade/maze loop is gated by
                // arc_done/maze_done.  When a previous cc_hra_step set the
                // level-win / game-over coordinator, finalise and leave state 21.
                if unsafe { cc_arc_done() } != 0 || unsafe { cc_maze_done() } != 0 {
                    unsafe {
                        cc_hra_final();
                    }
                    if unsafe { cc_acc_init_flag() } != 0 {
                        wr!(es_state, 22); /* level won -> dialog */
                        wr!(g_step_key, 0); /* drop the key that won the level */
                    } else {
                        wr!(es_state, unsafe { cc_end_state() }); /* game over */
                    }
                } else {
                    unsafe {
                        cc_hra_step();
                    }
                    if unsafe { cc_quit_pending() } != 0 {
                        wr!(es_state, 13);
                    } else if unsafe { cc_help_pending() } != 0 {
                        wr!(es_state, 40);
                    } else if unsafe { cc_inv_pending() } != 0 {
                        // Before opening the inventory / pause overlay clear the
                        // pending flag (so the menu does not re-open the instant it
                        // closes), clear inv_init so menu_init() re-paints fresh,
                        // and clear any queued item-activation dialog.
                        wr!(inv_pending_flag, 0);
                        wr!(inv_init, 0);
                        wr!(inv_done, 0);
                        wr!(inv_direct_done, 0);
                        wr!(pp_pending, 0);
                        wr!(pp_started, 0);
                        wr!(es_state, 23);
                    }
                }
                unsafe {
                    draw_state(21, rd!(gen));
                }
                wr!(gen, rd!(gen) + 1);
            }

            20 => {
                /* game-over dialog -- port of LOAD235.PAS strata_zivota. */
                if rd!(g_game_over_painted) == 0 {
                    unsafe {
                        game_over_paint();
                    }
                    wr!(g_game_over_painted, 1);
                }
                if rd!(g_auto_run) != 0 && rd!(g_game_over_done) == 0 && rd!(step_in_state) >= 1 {
                    wr!(g_step_key, 0x1c0d); /* auto-dismiss the game-over */
                }
                unsafe {
                    game_over_step();
                }
                if rd!(g_game_over_done) != 0 {
                    wr!(g_game_over_painted, 0);
                    wr!(g_game_over_done, 0);
                    wr!(es_state, 10); /* game over -> intro menu */
                }
                unsafe {
                    fb_expand();
                }
                wr!(gen, rd!(gen) + 1);
            }

            22 => {
                /* level-complete dialog -- port of SI35.PAS state 22. */
                if rd!(acc_painted) == 0 {
                    unsafe {
                        acc_paint();
                    }
                    wr!(acc_painted, 1);
                }
                unsafe {
                    acc_step();
                }
                if rd!(acc_done_flag) != 0 {
                    if rd!(acc_last) != 0 {
                        // DOS LOAD235.PAS accomplished (last-level branch): play the
                        // "theend" block as the terminal ending plays.
                        if unsafe { sound_enabled() } != 0 {
                            let cfg = rd!(g_cfg);
                            if cfg.snd_theend[0] != 0 {
                                unsafe {
                                    reload_sound(
                                        3,
                                        cfg.zvukovy_subor.as_ptr() as *const c_char,
                                        cfg.snd_theend.as_ptr() as *const c_char,
                                    );
                                }
                                unsafe {
                                    pust(3);
                                }
                            }
                        }
                        wr!(es_state, 10); /* last level -> ending */
                    } else {
                        wr!(g_old_level, rd!(g_old_level).wrapping_add(1)); /* inc(old_level) */
                        // Load the next level BEFORE the briefing, mirroring
                        // hra_init() -> load_predmet2, so state 30 / 21 see the new
                        // level's data.
                        let gly = rd!(g_levely);
                        let sub_or: [c_char; 12] = if !gly.is_null() {
                            let levels = unsafe { &*gly };
                            let ol = rd!(g_old_level) as usize;
                            if ol < 19 {
                                levels.lev[ol].subor
                            } else {
                                [0 as c_char; 12]
                            }
                        } else {
                            [0 as c_char; 12]
                        };
                        if sub_or[0] != 0 && !rd!(g_level_dat).is_null() {
                            let ol = rd!(g_old_level) as i32;
                            if ol >= 1 && ol <= 19 {
                                unsafe {
                                    load_level_map(
                                        rd!(g_level_dat),
                                        sub_or.as_ptr() as *const c_char,
                                    );
                                }
                                unsafe {
                                    cc_load_texture();
                                }
                                unsafe {
                                    cc_load_veci();
                                }
                                unsafe {
                                    cc_game_reset();
                                }
                                unsafe {
                                    check_visible(1);
                                }
                                wr!(level_loaded_for, rd!(g_old_level) as c_int);
                            }
                        }
                        unsafe {
                            briefing_reset();
                        } /* briefing := false */
                        wr!(es_state, 30);
                    }
                    wr!(acc_painted, 0);
                }
                unsafe {
                    fb_expand();
                }
                wr!(gen, rd!(gen) + 1);
            }

            23 => {
                /* inventory / pause overlay -- port of SI35.PAS state 23. */
                if rd!(pp_pending) != 0 {
                    unsafe {
                        pouzi_predmet_step();
                    }
                    unsafe {
                        fb_expand();
                    } /* vid_present */
                    if rd!(pp_done) != 0 {
                        // DONTUSE (command 47): the item was not consumed, so put
                        // it back into the level (pp_z>0 only for a committed
                        // inventory item; a direct-use 'V' dialog has pp_z=0).
                        if rd!(pp_z) > 0 && rd!(pp_return) == 0 {
                            unsafe {
                                ptr::addr_of_mut!(g_vec[rd!(pp_z) as usize].mie)
                                    .write(rd!(g_miestnost));
                            }
                        }
                        wr!(pp_pending, 0);
                        wr!(pp_started, 0);
                        if unsafe { cc_the_koniec() } != 0 {
                            unsafe {
                                cc_hra_final();
                            }
                            wr!(es_state, unsafe { cc_end_state() }); /* won / over */
                        } else {
                            wr!(es_state, 21); /* dialog done -> gameplay */
                            wr!(step_in_state, 0);
                        }
                    }
                } else {
                    if rd!(inv_init) == 0 {
                        unsafe {
                            menu_init();
                        }
                    }
                    unsafe {
                        menu_step();
                    }
                    unsafe {
                        fb_expand();
                    } /* vid_present */
                    if unsafe { cc_the_koniec() } != 0 {
                        unsafe {
                            cc_hra_final();
                        }
                        wr!(es_state, unsafe { cc_end_state() }); /* won / over */
                    } else if rd!(pp_pending) != 0 {
                        // menu_step queued an item-activation dialog: keep state 23
                        // so the next step runs pouzi_predmet_step() above.
                    } else if rd!(inv_direct_done) != 0 || rd!(inv_done) != 0 {
                        wr!(es_state, 21); /* menu finished -> game */
                        wr!(step_in_state, 0);
                    }
                }
                wr!(gen, rd!(gen) + 1);
            }

            9 => { /* done: terminal, no-op */ }

            _ => {
                wr!(es_state, 9);
            }
        }
    } /* close 'engine_switch block (C switch) */

    wr!(step_in_state, rd!(step_in_state) + 1);
}
// =====================================================================
// Rendering core (JxGRAF / JxEFEKT.PAS) -- split OUT of engine.c.
// These #[no_mangle] copies are the full-RUST build; the all-C baseline is
// engine_cc.c.  engine.c keeps extern decls (fb_draw.h + the externs above)
// so the all-C baseline (engine_cc.c) and full-RUST (this file) copies
// satisfy the C linker by name.
// =====================================================================

// fb_vput -- write one 8-bit pixel, clipped to the 640x480 buffer.  The C copy
// skips OOB writes; the bounds check mirrors it (a naive indexing would panic,
// so guard before indexing).
#[no_mangle]
pub unsafe extern "C" fn fb_vput(x: c_int, y: c_int, c: u8) {
    if x >= 0 && y >= 0 && (x as usize) < VB_W && (y as usize) < VB_H {
        let vb: &mut [u8; VB_W * VB_H] = unsafe { &mut *ptr::addr_of_mut!(video_buffer) };
        vb[(y as usize) * VB_W + (x as usize)] = c;
    }
}

// ---------------------------------------------------------------------------
// Font-loading helpers (LOAD235.PAS / BLOCKX.PAS).  engine_init() (engine.c)
// calls set_font() + load_real_palette() at startup; the extern decls in
// engine.c resolve these to the all-C copy (engine_cc.c) or the full-RUST copy
// (this file).  The font globals they populate (fontik[1..4096] + CharDX/CharDY/
// posuv) are DEFINED in engine.c and read by the ported font_draw_str.
//
//   SetFontScale      -- JxGRAF.PAS:2491  (dead: never-observed scale multipliers)
//   SetStartChar      -- JxGRAF.PAS:2502  (posuv = glyph of '0')
//   SetFont           -- JxGRAF.PAS:2507  (CharDX/CharDY metrics)
//   get_parax         -- BLOCKX.PAS:353   (space/NUL-delimited token scan)
//   font_load_block   -- BLOCKX.PAS Font_Load_block  (DAT font bitmap -> fontik)
//   set_font          -- LOAD235.PAS:2025  (FMOD/FMAIN -> MAIN.DAT, else sound DAT)
//   load_real_palette -- SI35.PAS engine_init  (DAT PALETA -> palx)
// ---------------------------------------------------------------------------

// SetFontScale(ScaleX,ScaleY) -- JxGRAF.PAS:2491.  Sets the (dead, never-observed)
// font-scale multipliers.  FontScaleX/Y are omitted from the Rust port (dead
// code, never observed in any probe), so this is just the guard.
#[no_mangle]
pub unsafe extern "C" fn SetFontScale(sx: c_int, sy: c_int) {
    if sx <= 0 || sy <= 0 {
        return;
    }
}

// SetStartChar(posx) -- JxGRAF.PAS:2502.  posuv = glyph index of '0'.
#[no_mangle]
pub unsafe extern "C" fn SetStartChar(posx: c_int) {
    wr!(posuv, posx);
}

// SetFont(FontPtr,w,h) -- JxGRAF.PAS:2507.  Records the font metrics (CharDX/CharDY);
// the Pascal 'Font' pointer is recorded in the C render core but the C side
// ignores it here ((void)FontPtr), so only w/h matter.  Mirrors C: guard on
// w==0||h==0, set CharDX/CharDY, then SetFontScale(1,1).
#[no_mangle]
pub unsafe extern "C" fn SetFont(FontPtr: *const u8, w: c_int, h: c_int) {
    let _ = FontPtr;
    if w == 0 || h == 0 {
        return;
    }
    wr!(CharDX, w);
    wr!(CharDY, h);
    SetFontScale(1, 1);
}

// get_parax(s,vystup,num) -- BLOCKX.PAS:353 (inline, non-EXT path).  Walks s from
// index 'num' (1-based), accumulating the non-space, non-NUL characters into
// vystup, and advances num until it passes length(s) or hits a space / NUL --
// exactly the Pascal repeat-until loop.  num is updated in place (the caller
// reuses it across the four token reads).
#[no_mangle]
pub unsafe extern "C" fn get_parax(
    s: *const u8,
    s_len: c_int,
    vystup: *mut c_char,
    num: *mut c_int,
) {
    let mut n: c_int = 0;
    unsafe { ptr::write(vystup, 0) }; // vystup[0] = '\0'
    let mut count: c_int = unsafe { ptr::read(num) }; // num (1-based cursor)
    loop {
        let ch: u8 = if count >= 1 && count <= s_len {
            unsafe { ptr::read(s.add(count as usize)) } // s[*num]
        } else {
            0
        };
        if ch != b' ' && ch != 0 {
            if n < 63 {
                unsafe { ptr::write(vystup.add(n as usize), ch as c_char) };
                n += 1;
            }
        }
        count += 1;
        if count > s_len {
            break;
        } /* num > length(s) */
        let nxt: u8 = unsafe { ptr::read(s.add(count as usize)) }; // s[*num]
        if nxt == b' ' || nxt == 0 {
            break;
        }
    }
    unsafe { ptr::write(vystup.add(n as usize), 0) }; // vystup[n] = '\0'
    unsafe { ptr::write(num, count) }; /* *num = count (advance cursor) */
}

// font_load_block(sub,kluc) -- BLOCKX.PAS Font_Load_block.  Loads the block into
// a 1-based view of the raw bytes, parses its header, copies the bitmap into
// fontik[1..fdlzka], and installs it with SetFont.  Reuses DAT reader
// dat_load_array().  The +SLACK blk[4107+16] makes the Pascal's 1-byte past-the-
// end read (flx^[fdlzka+num]) well-defined (reads 0, matching a heap block).
#[no_mangle]
pub unsafe extern "C" fn font_load_block(sub: *const c_char, kluc: *const c_char) {
    let mut blk: [u8; 4107 + 16] = [0u8; 4107 + 16];
    let mut st1: [u8; 256] = [0u8; 256];
    let mut st2: [c_char; 64] = [0 as c_char; 64];
    let mut v: c_long = 0;
    let blksz = unsafe { dat_load_array(sub, kluc, blk.as_mut_ptr(), blk.len() as c_int) };
    if blksz <= 0 {
        return;
    } /* block missing -> leave font as-is */

    // st1 := the leading NUL-terminated run of the block (the header).
    // flx^[k] (1-based) == blk[k-1] (0-based).  The header parse stops at the
    // first zero byte; blk is zero-filled, so the run terminates in-bounds.
    let mut count: c_int = 1;
    let mut s_len: c_int = 0;
    loop {
        let ch = unsafe { ptr::read(blk.as_ptr().add((count - 1) as usize)) }; // blk[count-1] = flx^[count]
        if ch != 0 {
            if s_len < 255 {
                unsafe { ptr::write(st1.as_mut_ptr().add((s_len + 1) as usize), ch) };
                s_len += 1;
            }
        }
        count += 1;
        let b = unsafe { ptr::read(blk.as_ptr().add((count - 1) as usize)) }; // blk[count-1] = flx^[count]
        if b == 0 {
            break;
        }
    }

    // get_parax + val parse the four header tokens: fdlzka fx fy ftransf.
    // count is reset to 1 before the first token (mirrors the Pascal).
    count = 1;
    get_parax(
        st1.as_ptr(),
        s_len,
        st2.as_mut_ptr(),
        &mut count as *mut c_int,
    );
    val(st2.as_ptr() as *const c_char, &mut v);
    let fdlzka = v;
    get_parax(
        st1.as_ptr(),
        s_len,
        st2.as_mut_ptr(),
        &mut count as *mut c_int,
    );
    val(st2.as_ptr() as *const c_char, &mut v);
    let fx = v;
    get_parax(
        st1.as_ptr(),
        s_len,
        st2.as_mut_ptr(),
        &mut count as *mut c_int,
    );
    val(st2.as_ptr() as *const c_char, &mut v);
    let fy = v;
    get_parax(
        st1.as_ptr(),
        s_len,
        st2.as_mut_ptr(),
        &mut count as *mut c_int,
    );
    val(st2.as_ptr() as *const c_char, &mut v);
    let ftransf = v;

    // fontik[f] := flx^[f+num]  (f=1..fdlzka).
    // flx^[k] (1-based) == blk[k-1] (0-based), so fontik[f] = blk[f+num-1]
    // = blk[idx] with idx = f+num-1.  (Reading blk[idx-1] was an off-by-one
    // that shifted every glyph by one row.)  The blk.len() guard keeps the
    // read in-bounds; for realistic font blocks idx << 4123, so it matches C.
    // fontik is [u8;4097]: addr_of_mut! gives *mut [u8;4097], so rebase to
    // *mut u8 and index by byte offset (f), not by array element.
    let fb: *mut u8 = ptr::addr_of_mut!(fontik) as *mut u8;
    let mut f: c_int = 1;
    while f <= fdlzka as c_int {
        let idx = f + count - 1;
        let byte = if idx >= 1 && idx <= blksz && (idx as usize) < blk.len() {
            unsafe { ptr::read(blk.as_ptr().add(idx as usize)) }
        } else {
            0
        };
        unsafe { ptr::write(fb.add(f as usize), byte) };
        f += 1;
    }

    wr!(posuv, -(ftransf as c_int)); /* SetStartChar(-(int)ftransf) */
    // SetFont(fontik, (int)fx, (int)fy)  (FontPtr ignored, see SetFont)
    wr!(CharDX, fx as c_int);
    wr!(CharDY, fy as c_int);
    SetFontScale(1, 1);
}

// set_font(s) -- LOAD235.PAS:2025.  def_font='FMOD' / def_font2='FMAIN' load from
// the main data DAT (input_file = 'MAIN.DAT'); any other font name loads from the
// sound DAT (g_cfg.zvukovy_subor).
#[no_mangle]
pub unsafe extern "C" fn set_font(s: *const c_char) {
    let s_cstr = unsafe { core::ffi::CStr::from_ptr(s) };
    let fmod = core::ffi::CStr::from_bytes_with_nul(b"FMOD\0").unwrap();
    let fmain = core::ffi::CStr::from_bytes_with_nul(b"FMAIN\0").unwrap();
    if s_cstr == fmod || s_cstr == fmain {
        // NB: a bare `"MAIN.DAT".as_ptr()` is NOT reliably NUL-terminated in
        // the Rust .rodata layout -- the compiler can place it immediately
        // next to the following literal (the WAV-header string in sound.rs)
        // with no terminator, so CStr reads "MAIN.DATRIFFWAVEfmt data." and
        // the 8-byte DAT key match fails -> font never loads -> CharDX stays 0
        // -> no menu text renders.  Use the explicit NUL-terminated buffer,
        // exactly like cc_draw_gif_block's MAIN_DAT_KEY below.
        unsafe {
            font_load_block(MAIN_DAT_KEY.as_ptr() as *const c_char, s);
        }
    } else {
        let zv = rd!(g_cfg).zvukovy_subor;
        unsafe {
            font_load_block(zv.as_ptr() as *const c_char, s);
        }
    }
}

// load_real_palette(void) -- Load the REAL 256 RGB triplets from the DAT PALETA
// block into palx (mirrors SI35.PAS engine_init's
// load_palette_block(input_file, '>PALETA', palx)).  load_palette_block strips the
// leading '>' (BLOCKX.out_string), reads the 768-byte PALETA block straight from
// MAIN.DAT, and unpacks it into 256 t_palette triplets verbatim (8-bit r,v,b --
// no shr-2 darkening).  palx[0] is colour 0 (black).
// NUL-terminated DAT block names, as fixed byte arrays (NOT str-literal
// `.as_ptr()`): the DAT reader reads these via CStr, and the codebase's
// established pattern -- see GZAL_KEY / GLIST_KEY / CONFIG_BLOCK_KEY -- is
// explicit byte arrays with a trailing 0. (A str-literal `.as_ptr()` here
// bled past the end into the adjacent "interrup..." literal, so CStr read
// "MAIN.DATinterrup..." and found no such DAT -> palette stayed black.)
const REAL_PALETASUB: [c_char; 9] = [
    b'M' as c_char,
    b'A' as c_char,
    b'I' as c_char,
    b'N' as c_char,
    b'.' as c_char,
    b'D' as c_char,
    b'A' as c_char,
    b'T' as c_char,
    0,
];
const REAL_PALETAKEY: [c_char; 8] = [
    b'>' as c_char,
    b'P' as c_char,
    b'A' as c_char,
    b'L' as c_char,
    b'E' as c_char,
    b'T' as c_char,
    b'A' as c_char,
    0,
];

#[no_mangle]
pub unsafe extern "C" fn load_real_palette() {
    // input_file in the Pascal = the main data DAT (MAIN.DAT). The engine is
    // always launched from the data directory, so the relative name resolves.
    unsafe {
        load_palette_block(
            REAL_PALETASUB.as_ptr(),
            REAL_PALETAKEY.as_ptr(),
            ptr::addr_of_mut!(palx) as *mut TPalette,
        );
    }
}

// fb_vfill -- fill the whole 640x480 8-bit back buffer with one colour index
// (C: memset(video_buffer, c, VBUFSZ)).  c is truncated to a byte like memset.
#[no_mangle]
pub unsafe extern "C" fn fb_vfill(c: c_int) {
    let vb: &mut [u8; VB_W * VB_H] = unsafe { &mut *ptr::addr_of_mut!(video_buffer) };
    vb.fill(c as u8);
}

// fb_vrect -- filled rectangle (args in any order).  Swap to order, then
// iterate [x0,x1)x[y0,y1) writing each pixel via fb_vput (which clips).
#[no_mangle]
pub unsafe extern "C" fn fb_vrect(
    mut x0: c_int,
    mut y0: c_int,
    mut x1: c_int,
    mut y1: c_int,
    c: u8,
) {
    if x0 > x1 {
        core::mem::swap(&mut x0, &mut x1);
    }
    if y0 > y1 {
        core::mem::swap(&mut y0, &mut y1);
    }
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            fb_vput(x, y, c);
            x += 1;
        }
        y += 1;
    }
}

// fb_vchar -- draw one DAT-font glyph cell: fill the CharDX x CharDY cell with
// 'bg', then paint the lit pixels with 'fg' (JxGRAF core via font_draw_str).
#[no_mangle]
pub unsafe extern "C" fn fb_vchar(x: c_int, y: c_int, ch: u8, fg: u8, bg: u8) {
    let tmp = [ch, 0];
    let cdx = rd!(CharDX);
    let cdy = rd!(CharDY);
    let mut n = 0;
    while n < cdy {
        let mut h = 0;
        while h < cdx {
            fb_vput(x + h, y + n, bg);
            h += 1;
        }
        n += 1;
    }
    font_draw_str(tmp.as_ptr() as *const c_char, x, y, fg, 0);
}

// fb_vstr -- draw a NUL-terminated string at (x,y), advancing CharDX per glyph.
#[no_mangle]
pub unsafe extern "C" fn fb_vstr(mut x: c_int, y: c_int, s: *const c_char, fg: u8, bg: u8) {
    let s = unsafe { core::ffi::CStr::from_ptr(s) }.to_bytes();
    let cdx = rd!(CharDX);
    let mut i = 0;
    while i < s.len() {
        fb_vchar(x, y, s[i], fg, bg);
        x += cdx;
        i += 1;
    }
}

// fb_vstr_nobg -- draw a NUL-terminated string WITHOUT the per-glyph bg fill
// (glyph-only, mirrors Pascal print_normal/Printr).  Used by menu items so the
// GLIST/menu-box interior shows through the letters.
#[no_mangle]
pub unsafe extern "C" fn fb_vstr_nobg(mut x: c_int, y: c_int, s: *const c_char, col: u8) {
    let s = unsafe { core::ffi::CStr::from_ptr(s) }.to_bytes();
    let cdx = rd!(CharDX);
    let mut i = 0;
    while i < s.len() {
        let tmp = [s[i], 0];
        font_draw_str(tmp.as_ptr() as *const c_char, x, y, col, 0);
        x += cdx;
        i += 1;
    }
}

// font_draw_str -- JxGRAF.PAS Printr / Printx rendering core.  Draws the
// NUL-terminated string with the current DAT font; each lit pixel (row byte
// b>=128) writes `col` into the 8-bit video_buffer.  The index arithmetic,
// MSB-first bit walk, ByteRange and the glyph walk mirror the Pascal verbatim.
//
// NOTE: the C copy also computes `Size = FontScaleX*CDX`, `DataIndex +=
// FontScaleX` and `i += FontScaleY` -- all dead (never observed), so the Rust
// port omits them (no output effect; FontScaleX/Y are therefore not exposed).
#[no_mangle]
pub unsafe extern "C" fn font_draw_str(
    s: *const c_char,
    x: c_int,
    y: c_int,
    col: u8,
    _roll: c_int,
) {
    let s = unsafe { core::ffi::CStr::from_ptr(s) }.to_bytes();
    let cdx = rd!(CharDX);
    let cdy = rd!(CharDY);
    if cdx == 0 {
        return;
    } /* Font==NIL guard */
    let byte_range = 1 + (cdx - 1) >> 3;
    let pos = rd!(posuv);
    let fk: &[u8; 4097] = unsafe { &*ptr::addr_of!(fontik) };
    let mut b: u8 = 0;
    for (c, &byte) in s.iter().enumerate() {
        let mut index = ((byte as i32 + pos) as u32) * byte_range as u32 * cdy as u32 - 1u32;
        for n in 0..cdy {
            for h in 0..cdx {
                if h & 7 == 0 {
                    index += 1;
                    b = if index <= 4096 { fk[index as usize] } else { 0 };
                }
                if b >= 128 {
                    fb_vput(x + h + c as c_int * cdx, y + n, col);
                }
                b = b << 1;
            }
        }
    }
}

// real_length(s) -- JxEFEKT.PAS.  The proportional on-screen width (px) of s:
// each non-space char advances lsign+2 (widest lit column); a space advances
// chardx.  This is the width TPrint uses to centre text (NOT length*chardx).
#[no_mangle]
pub unsafe extern "C" fn real_length(s: *const c_char) -> c_int {
    let s = unsafe { core::ffi::CStr::from_ptr(s) }.to_bytes();
    let cdx = rd!(CharDX);
    let cdy = rd!(CharDY);
    if cdx == 0 {
        return 0;
    } /* Font==NIL guard */
    let byte_range = 1 + (cdx - 1) >> 3;
    let pos = rd!(posuv);
    let fk: &[u8; 4097] = unsafe { &*ptr::addr_of!(fontik) };
    let mut b: u8 = 0;
    let mut x: c_int = 0;
    for (c, &byte) in s.iter().enumerate() {
        let mut index = ((byte as i32 + pos) as u32) * byte_range as u32 * cdy as u32 - 1u32;
        let mut lsign: c_int = 0;
        for n in 0..cdy {
            for h in 0..cdx {
                if h & 7 == 0 {
                    index += 1;
                    b = if index <= 4096 { fk[index as usize] } else { 0 };
                }
                if (b >= 128) && (h > lsign) {
                    lsign = h;
                }
                b = b << 1;
            }
        }
        if byte != b' ' {
            x += lsign + 2;
        } else {
            x += cdx;
        }
    }
    x
}

// tprint_draw -- JxEFEKT.PAS TPrint.print.  Centers when center=true, draws a
// shadow copy at (x+px,y+py) in shadow_color when shadow=true, then the main
// glyph at (x,y) in text_color (print_normal / fb_vstr_nobg semantics).
#[no_mangle]
pub unsafe extern "C" fn tprint_draw(
    s: *const c_char,
    mut x: c_int,
    y: c_int,
    text_color: u8,
    ppx: c_int,
    ppy: c_int,
    shadow_color: u8,
    center: c_int,
    shadow: c_int,
) {
    if center != 0 {
        x = (VB_W as c_int - 1) / 2 - real_length(s) / 2; /* getmaxx div 2 = 319 */
    }
    if shadow != 0 {
        fb_vstr_nobg(x + ppx, y + ppy, s, shadow_color);
    }
    fb_vstr_nobg(x, y, s, text_color);
}

/* ===================================================================== */
/* FRAMEBUFFER PRIMITIVES (split OUT of engine.c). The */
/* low-level sector/line blitters the higher-level font core (fb_vstr/  */
/* fb_vchar) and the still-C consumers (print_texture / check_visible)  */
/* build on.  getseg / putseg2 are called here; read_linepos /          */
/* write_linepos are the byte-exact line read/write the sectors compose */
/* from.  cc_rectangle2 is the pixel-fill the HUD bar decorative frame  */
/* draws.  putseg / putseg2_mix / the characteristic* blitters          */
/* (karakter / init_charakter / vypni_charakter) were split here        */
/* getseg2 / putseg3 / putseg2_rev / putseg2_rev_mix / */
/* putseg2_ar / getcol / cc_ar were split here. */
/*                                                                      */
/* Faithful copies: same index math (num*gd*gs "word wrap"), same        */
/* byte walk over lajna[1024], same fb_vput fill.  video_buffer/lajna/   */
/* VB_W/VB_H mirror engine.c's FBW=640.  putseg / putseg2_mix / the      */
/* characteristic* blitters and the sector-variant family */
/* mirror the C `static` / extern linkage; cc_ar() now binds */
/* ar[] directly (see the extern `pub static mut ar` above).            */
/* ===================================================================== */

/* read_linepos(gx,gy,gd,buf) -- read `gd` bytes at column gx,row gy. */
#[no_mangle]
pub unsafe extern "C" fn read_linepos(gx: c_uint, gy: c_uint, gd: c_uint, buf: *mut u8) {
    let vb: *const u8 = ptr::addr_of!(video_buffer) as *const u8;
    let base = (gy as usize) * VB_W + (gx as usize);
    for gff in 0..gd as usize {
        // buf offset is 0-based (gff); the framebuffer offset is base+gff.
        // (The earlier port indexed buf with base+gff too -- out of bounds
        // against the 1024-byte lajna scratch, corrupting adjacent palx.)
        unsafe { buf.add(gff).write(*vb.add(base + gff)) };
    }
}

/* write_linepos(gx,gy,gd,buf) -- write `gd` bytes at column gx,row gy. */
#[no_mangle]
pub unsafe extern "C" fn write_linepos(gx: c_uint, gy: c_uint, gd: c_uint, buf: *const u8) {
    let vb: *mut u8 = ptr::addr_of_mut!(video_buffer) as *mut u8;
    let base = (gy as usize) * VB_W + (gx as usize);
    for gff in 0..gd as usize {
        // framebuffer offset is base+gff; buf offset is 0-based (gff).
        unsafe { vb.add(base + gff).write(*buf.add(gff)) };
    }
}

/* getseg(gx,gy,gd,gs,num,aw) -- load a sector (gd wide, gs tall) into aw. */
#[no_mangle]
pub unsafe extern "C" fn getseg(
    gx: c_uint,
    gy: c_uint,
    gd: c_uint,
    gs: c_uint,
    num: c_uint,
    aw: *mut u8,
) {
    let cxx = (num as usize) * (gd as usize) * (gs as usize); /* word wrap */
    let la: *const u8 = ptr::addr_of!(lajna) as *const u8;
    for gf in 0..gs as usize {
        unsafe {
            read_linepos(
                gx,
                (gf as c_uint) + gy,
                gd,
                ptr::addr_of_mut!(lajna) as *mut u8,
            )
        };
        for gff in 0..gd as usize {
            let idx = cxx + (gf * gs as usize) + gff;
            unsafe { aw.add(idx).write(la.add(gff).read()) };
        }
    }
}

/* putseg2(gx,gy,gd,gs,num,col,aw) -- store a sector, skipping colour col. */
#[no_mangle]
pub unsafe extern "C" fn putseg2(
    gx: c_uint,
    gy: c_uint,
    gd: c_uint,
    gs: c_uint,
    num: c_uint,
    col: c_uint,
    aw: *mut u8,
) {
    let cxx = (num as usize) * (gd as usize) * (gs as usize); /* word wrap */
    let la: *const u8 = ptr::addr_of!(lajna) as *const u8;
    let la_mut: *mut u8 = ptr::addr_of_mut!(lajna) as *mut u8;
    for gf in 0..gd as usize {
        unsafe { read_linepos(gx, (gf as c_uint) + gy, gd, la_mut) };
        for gff in 0..gs as usize {
            let idx = cxx + (gf * gs as usize) + gff;
            let v = unsafe { *aw.add(idx) };
            if v != col as u8 {
                unsafe { la_mut.add(gff).write(v) };
            }
        }
        unsafe { write_linepos(gx, (gf as c_uint) + gy, gd, la) };
    }
}

/* putseg(gx,gy,gd,gs,num,aw) -- store a sector (gd wide, gs tall) from aw.
 * PORTED TO engine_cc. Rust mirror of engine.c's static putseg. */
unsafe fn putseg(gx: c_uint, gy: c_uint, gd: c_uint, gs: c_uint, num: c_uint, aw: *mut u8) {
    let cxx = (num as usize) * (gd as usize) * (gs as usize); /* word wrap */
    let la: *mut u8 = ptr::addr_of_mut!(lajna) as *mut u8;
    for gf in 0..gd as usize {
        for gff in 0..gs as usize {
            let idx = (cxx + (gf * gs as usize)) + gff;
            unsafe { la.add(gff).write(*aw.add(idx)) };
        }
        unsafe { write_linepos(gx, (gf as c_uint) + gy, gd, la) };
    }
}

/* putseg2_mix(gx,gy,gd,gs,num,col,aw,num2,av) -- blend a sector from aw,
 * replacing the transparent colour with the matching cell from av.
 * PORTED TO engine_cc. Rust mirror of engine.c's static
 * putseg2_mix. */
unsafe fn putseg2_mix(
    gx: c_uint,
    gy: c_uint,
    gd: c_uint,
    gs: c_uint,
    num: c_uint,
    col: c_uint,
    aw: *mut u8,
    num2: c_uint,
    av: *mut u8,
) {
    let cxx = (num as usize) * (gd as usize) * (gs as usize); /* word wrap */
    let la: *const u8 = ptr::addr_of!(lajna) as *const u8;
    let la_mut: *mut u8 = ptr::addr_of_mut!(lajna) as *mut u8;
    for gf in 0..gd as usize {
        let cxx2 = cxx + (gf * gs as usize);
        let cxx3 = (num2 as usize) * (gd as usize) * (gs as usize) + (gf * gs as usize);
        for gff in 0..gs as usize {
            let a = cxx2 + gff;
            let v = unsafe { *aw.add(a) };
            if v == col as u8 {
                unsafe { la_mut.add(gff).write(*av.add(cxx3 + gff)) };
            } else {
                unsafe { la_mut.add(gff).write(v) };
            }
        }
        unsafe { write_linepos(gx, (gf as c_uint) + gy, gd, la) };
    }
}

/* characteristic(chx,chy,choldx,choldy,chpoloha,chbuf,am) -- move the panak
 * avatar: erase at the old cell, load the new one, repaint.  PORTED TO
 * engine_cc. Rust mirror of engine.c's extern karakter. */
#[no_mangle]
pub unsafe extern "C" fn karakter(
    chx: c_uint,
    chy: c_uint,
    choldx: c_uint,
    choldy: c_uint,
    chpoloha: c_uint,
    chbuf: c_uint,
    am: *mut u8,
) {
    let sx: c_uint = rd!(sizex);
    let sy: c_uint = rd!(sizey);
    if chx != choldx || chy != choldy {
        unsafe { putseg(choldx, choldy, sx, sy, chbuf, am) };
        unsafe { getseg(chx, chy, sx, sy, chbuf, am) };
        unsafe { putseg2(chx, chy, sx, sy, chpoloha, 13, am) };
    } else {
        unsafe { putseg2_mix(chx, chy, sx, sy, chpoloha, 13, am, chbuf, am) };
    }
}

/* characteristic init: set the cell size and draw the initial pose.
 * PORTED TO engine_cc. Rust mirror of engine.c's extern
 * init_charakter. */
#[no_mangle]
pub unsafe extern "C" fn init_charakter(
    chsizex: c_uint,
    chsizey: c_uint,
    chx: c_uint,
    chy: c_uint,
    chpoloha: c_uint,
    chbuf: c_uint,
    am: *mut u8,
) {
    wr!(sizex, chsizex);
    wr!(sizey, chsizey);
    unsafe { getseg(chx, chy, rd!(sizex), rd!(sizey), chbuf, am) };
    unsafe { putseg2(chx, chy, rd!(sizex), rd!(sizey), chpoloha, 13, am) };
}

/* vypni_charakter: restore the screen behind the panak (erase it).
 * PORTED TO engine_cc. Rust mirror of engine.c's extern
 * vypni_charakter. */
#[no_mangle]
pub unsafe extern "C" fn vypni_charakter(
    choldx: c_uint,
    choldy: c_uint,
    chbuf: c_uint,
    am: *mut u8,
) {
    let sx: c_uint = rd!(sizex);
    let sy: c_uint = rd!(sizey);
    unsafe { putseg(choldx, choldy, sx, sy, chbuf, am) };
}

/* cc_rectangle2(x1,y1,x2,y2,col) -- fill x2 wide, y2 tall at (x1,y1). */
#[no_mangle]
pub unsafe extern "C" fn cc_rectangle2(x1: c_int, y1: c_int, x2: c_int, y2: c_int, col: u8) {
    let xx_end = x1 + x2;
    let yy_end = y1 + y2;
    let mut yy = y1;
    while yy < yy_end {
        let mut xx = x1;
        while xx < xx_end {
            fb_vput(xx, yy, col);
            xx += 1;
        }
        yy += 1;
    }
}
/* cc_line(x1,y1,x2,y2,col) -- Bresenham line stroke.  Private (static) in
engine.c; only cc_stvorec2 calls it.  Rust mirror of engine.c's cc_line. */
unsafe fn cc_line(mut x1: c_int, mut y1: c_int, x2: c_int, y2: c_int, col: u8) {
    let dx = if x2 > x1 { x2 - x1 } else { x1 - x2 };
    let dy = if y2 > y1 { y2 - y1 } else { y1 - y2 };
    let sx: c_int = if x1 < x2 { 1 } else { -1 };
    let sy: c_int = if y1 < y2 { 1 } else { -1 };
    let mut err = dx - dy;
    loop {
        fb_vput(x1, y1, col);
        if x1 == x2 && y1 == y2 {
            break;
        }
        let e2 = err;
        if e2 > -dy {
            err -= dy;
            x1 += sx;
        }
        if e2 < dx {
            err += dx;
            y1 += sy;
        }
    }
}

/* cc_stvorec2(x,y,x1,y1,col1,col2,num) -- JXMENU.stvorec2: stroke a `num`-pixel
thick border rectangle (border colour col1+f), then fill its interior with
col2.  #[no_mangle] extern; the ported draw_state() calls it.  Rust mirror
of engine.c's cc_stvorec2 (uses cc_line + cc_rectangle2). */
#[no_mangle]
pub unsafe extern "C" fn cc_stvorec2(
    x: c_int,
    y: c_int,
    x1: c_int,
    y1: c_int,
    col1: c_int,
    col2: c_int,
    num: c_int,
) {
    let mut f: c_int = 0;
    while f < num {
        unsafe {
            cc_line(x + f, y + f, x1 + x - f, y + f, (col1 + f) as u8);
        }
        unsafe {
            cc_line(x + f, y + f, x + f, y + y1 - f, (col1 + f) as u8);
        }
        unsafe {
            cc_line(x1 + x - f, y + f, x1 + x - f, y + y1 - f, (col1 + f) as u8);
        }
        unsafe {
            cc_line(x + f, y1 + y - f, x1 + x - f, y1 + y - f, (col1 + f) as u8);
        }
        f += 1;
    }
    /* interior fill (after the border) -- colour 0 (black) here. */
    unsafe {
        cc_rectangle2(x + f, y + f, x1 - f * 2, y1 - f * 2, col2 as u8);
    }
}

/* check_visible(get_back) -- LOAD235.PAS:1595.  Gate each object's visibility
on the discovery map g_bl (the "hidden in dark" mechanic): an object in the
room is visible only when its tile has been discovered, i.e.
g_bl[(x-8) div 16, y div 16], or when it is the level-complete door
(funk=9, inf1=1, mie=miestnost) which is revealed regardless of the fog.
#[no_mangle] extern; the ported engine_step_core() (panak) calls it.  Rust
mirror of engine.c's check_visible.  The sprite save/restore is dropped
(the sprite is always in g_handle4 in the C-C engine). */
#[no_mangle]
pub unsafe extern "C" fn check_visible(get_back: u8) {
    let _ = get_back; /* sprite always in g_handle4   */
    if rd!(st).stav != 2 && rd!(st).stav != 4 {
        return;
    }
    if rd!(maze_bl_active) == 0 {
        return;
    }
    let nahn = rd!(g_nahrane_veci);
    let gbl: &[[u8; 27]; 40] = unsafe { &*ptr::addr_of!(g_bl) };
    let mut f = 1usize;
    while f <= nahn as usize {
        /* read fields into locals (avoid holding a borrow across the writes) */
        let v: &TPredmet = unsafe { &*ptr::addr_of!(g_vec[f]) };
        let x: c_int = v.x as c_int;
        let y: c_int = v.y as c_int;
        let cx = if x >= 8 { (x - 8) / 16 } else { 0 };
        let cy = y / 16;
        let cx = if cx < 0 {
            0
        } else if cx > MIE_X as c_int {
            MIE_X as c_int
        } else {
            cx
        };
        let cy = if cy < 0 {
            0
        } else if cy > MIE_Y as c_int {
            MIE_Y as c_int
        } else {
            cy
        };
        let revealed = gbl[cx as usize][cy as usize] != 0
            || (v.funk == 9 && v.inf1 == 1 && v.mie == rd!(g_miestnost));
        if revealed {
            if v.visible == 0 {
                unsafe {
                    ptr::addr_of_mut!(g_vec[f].change).write(1);
                }
            }
            unsafe {
                ptr::addr_of_mut!(g_vec[f].visible).write(1);
            }
        } else {
            if v.visible != 0 {
                unsafe {
                    ptr::addr_of_mut!(g_vec[f].change).write(1);
                }
            }
            unsafe {
                ptr::addr_of_mut!(g_vec[f].visible).write(0);
            }
        }
        f += 1;
    }
}

/* print_texture(void) -- LOAD235.PAS: draw the st.mie grid.  On stav 2/4 draw
only discovered tiles (g_bl[f][ff]); on stav 1/3/5 draw every cell and
record the layout in g_bl (revealing everything), dropping stav 3 -> 2.
Then centre the level name (tx[ja,20]+st.meno) + objective (sprava) via
printc().  #[no_mangle] extern; the ported draw_state() calls it.  Rust
mirror of engine.c's print_texture (uses putseg2). */
#[no_mangle]
pub unsafe extern "C" fn print_texture() {
    let mut stg = *unsafe { &*ptr::addr_of!(st) }; /* Copy of the stage */
    let g_te_ptr = ptr::addr_of_mut!(g_te[0]) as *mut u8;
    if stg.stav == 2 || stg.stav == 4 {
        if rd!(maze_bl_active) == 0 {
            let mut f = 0usize;
            while f <= MIE_X {
                let mut ff = 0usize;
                while ff <= MIE_Y {
                    if stg.mie[f][ff] < rd!(g_invisible) {
                        unsafe {
                            putseg2(
                                (f * 16 + 8) as c_uint,
                                (ff * 16) as c_uint,
                                rd!(resx),
                                rd!(resy),
                                stg.mie[f][ff] as c_uint,
                                13,
                                g_te_ptr,
                            )
                        };
                    }
                    ff += 1;
                }
                f += 1;
            }
        } else {
            let gbl: &[[u8; 27]; 40] = unsafe { &*ptr::addr_of!(g_bl) };
            let mut f = 0usize;
            while f <= MIE_X {
                let mut ff = 0usize;
                while ff <= MIE_Y {
                    if gbl[f][ff] != 0 && stg.mie[f][ff] < rd!(g_invisible) {
                        unsafe {
                            putseg2(
                                (f * 16 + 8) as c_uint,
                                (ff * 16) as c_uint,
                                rd!(resx),
                                rd!(resy),
                                stg.mie[f][ff] as c_uint,
                                13,
                                g_te_ptr,
                            )
                        };
                    }
                    ff += 1;
                }
                f += 1;
            }
        }
    } else {
        let gbl: &mut [[u8; 27]; 40] = unsafe { &mut *ptr::addr_of_mut!(g_bl) };
        let mut f = 0usize;
        while f <= MIE_X {
            let mut ff = 0usize;
            while ff <= MIE_Y {
                if stg.mie[f][ff] < rd!(g_invisible) {
                    unsafe {
                        putseg2(
                            (f * 16 + 8) as c_uint,
                            (ff * 16) as c_uint,
                            rd!(resx),
                            rd!(resy),
                            stg.mie[f][ff] as c_uint,
                            13,
                            g_te_ptr,
                        )
                    };
                }
                if rd!(maze_bl_active) != 0 {
                    gbl[f][ff] = 1;
                }
                ff += 1;
            }
            f += 1;
        }
        if rd!(maze_bl_active) != 0 && stg.stav == 3 {
            stg.stav = 2;
            wr!(st, stg);
        }
    }
    /* print_texture tail: centre the level name + objective via printc().
    draw_lifes() is painted by draw_hud(), so it is not repeated here. */
    if stg.meno[0] != 0 {
        let name_ptr = stg.meno.as_ptr() as *const c_char;
        let name_off = if unsafe { *name_ptr } == (b'>' as c_char) {
            1
        } else {
            0
        };
        /* s = TX(g_ja,20) + st.meno(+name_off)  (snprintf "%s%s") */
        let mut s: [c_char; 64] = [0 as c_char; 64];
        let mut len = 0usize;
        let tx = unsafe { core::ffi::CStr::from_ptr(tx_ptr(rd!(g_ja), 20)) };
        for &b in tx.to_bytes() {
            if len >= 63 {
                break;
            }
            s[len] = b as c_char;
            len += 1;
        }
        let nm = unsafe { core::ffi::CStr::from_ptr(name_ptr.add(name_off)) };
        for &b in nm.to_bytes() {
            if len >= 63 {
                break;
            }
            s[len] = b as c_char;
            len += 1;
        }
        s[len] = 0 as c_char;
        let x = 319 - ((len as c_int) * rd!(CharDX)) / 2; /* printc: getmaxx/2 = 319 */
        unsafe {
            fb_vstr_nobg(x, HUD_VYPISY - 9, s.as_ptr() as *const c_char, 15);
        }
        /* objective: sprava  (snprintf "%s") */
        let sp = unsafe { core::ffi::CStr::from_ptr(sprava.as_ptr() as *const c_char) };
        let slen = sp.to_bytes().len();
        let x = 319 - ((slen as c_int) * rd!(CharDX)) / 2;
        unsafe {
            fb_vstr_nobg(x, HUD_VYPISY - 27, s.as_ptr() as *const c_char, 60);
        }
    }
}

/* ===================================================================== */
/* SECTOR-VARIANT BLITTERS + HELPERS (split OUT of engine.c). */
/*                                                                       */
/* The sector-copy / blend / mirror family the ported cc_* draws build  */
/* on.  getseg2 / putseg3 / putseg2_rev_mix are private (no engine.c     */
/* caller remains); putseg2_rev / putseg2_ar / getcol / cc_ar are        */
/* #[no_mangle] externs, mirroring the engine.c linkage.  Faithful      */
/* copies: same num*gd*gs "word wrap" index math, same lajna[1024] byte  */
/* walk, built on the now-ported read_linepos / write_linepos.          */
/* ===================================================================== */

/* getseg2(gx,gy,gd,gs,num,col,aw) -- load a sector, skipping transparent
 * colour col from the screen line.  Rust mirror of engine.c's static
 * getseg2. */
unsafe fn getseg2(
    gx: c_uint,
    gy: c_uint,
    gd: c_uint,
    gs: c_uint,
    num: c_uint,
    col: c_uint,
    aw: *mut u8,
) {
    let cxx = (num as usize) * (gd as usize) * (gs as usize); /* word wrap */
    let la: *const u8 = ptr::addr_of!(lajna) as *const u8;
    let la_mut: *mut u8 = ptr::addr_of_mut!(lajna) as *mut u8;
    for gf in 0..gs as usize {
        unsafe { read_linepos(gx, (gf as c_uint) + gy, gd, la_mut) };
        for gff in 0..gd as usize {
            let idx = (cxx + (gf * gs as usize)) + gff;
            let v = unsafe { la.add(gff).read() };
            if v != col as u8 {
                unsafe { aw.add(idx).write(v) };
            }
        }
    }
}

/* putseg3(gx,gy,gd,gs,num,col,col2,aw) -- store a sector, forcing cells
 * equal to col to col2.  Rust mirror of engine.c's static putseg3. */
unsafe fn putseg3(
    gx: c_uint,
    gy: c_uint,
    gd: c_uint,
    gs: c_uint,
    num: c_uint,
    col: c_uint,
    col2: c_uint,
    aw: *mut u8,
) {
    let cxx = (num as usize) * (gd as usize) * (gs as usize); /* word wrap */
    let la: *const u8 = ptr::addr_of!(lajna) as *const u8;
    let la_mut: *mut u8 = ptr::addr_of_mut!(lajna) as *mut u8;
    for gf in 0..gd as usize {
        unsafe { read_linepos(gx, (gf as c_uint) + gy, gd, la_mut) };
        for gff in 0..gs as usize {
            let idx = (cxx + (gf * gs as usize)) + gff;
            if unsafe { aw.add(idx).read() } != col as u8 {
                unsafe { la_mut.add(gff).write(col2 as u8) };
            }
        }
        unsafe { write_linepos(gx, (gf as c_uint) + gy, gd, la) };
    }
}

/* putseg2_rev(gx,gy,gd,gs,num,col,aw) -- mirrored sector, skip col.
 * PORTED TO engine_cc. Used by cc_print_predmet2. Rust mirror
 * of engine.c's extern putseg2_rev.  wrapping_sub mirrors the C
 * `(unsigned int)(cxx2 - gff)` word wrap. */
#[no_mangle]
pub unsafe extern "C" fn putseg2_rev(
    gx: c_uint,
    gy: c_uint,
    gd: c_uint,
    gs: c_uint,
    num: c_uint,
    col: c_uint,
    aw: *mut u8,
) {
    let cxx = (num as usize) * (gd as usize) * (gs as usize); /* word wrap */
    let la: *const u8 = ptr::addr_of!(lajna) as *const u8;
    let la_mut: *mut u8 = ptr::addr_of_mut!(lajna) as *mut u8;
    for gf in 0..gd as usize {
        unsafe { read_linepos(gx, (gf as c_uint) + gy, gd, la_mut) };
        let cxx2 = cxx + (gf * gs as usize) + (gd as usize).wrapping_sub(1);
        for gff in 0..gs as usize {
            let a = cxx2.wrapping_sub(gff as usize); /* wraps like word */
            let v = unsafe { aw.add(a).read() };
            if v != col as u8 {
                unsafe { la_mut.add(gff).write(v) };
            }
        }
        unsafe { write_linepos(gx, (gf as c_uint) + gy, gd, la) };
    }
}

/* putseg2_rev_mix(gx,gy,gd,gs,num,col,aw,num2,av) -- mirrored-sector
 * blend.  Rust mirror of engine.c's static putseg2_rev_mix. */
unsafe fn putseg2_rev_mix(
    gx: c_uint,
    gy: c_uint,
    gd: c_uint,
    gs: c_uint,
    num: c_uint,
    col: c_uint,
    aw: *mut u8,
    num2: c_uint,
    av: *mut u8,
) {
    let cxx = (num as usize) * (gd as usize) * (gs as usize); /* word wrap */
    let la: *const u8 = ptr::addr_of!(lajna) as *const u8;
    let la_mut: *mut u8 = ptr::addr_of_mut!(lajna) as *mut u8;
    for gf in 0..gd as usize {
        let cxx2 = cxx + (gf * gs as usize) + (gd as usize).wrapping_sub(1);
        let cxx3 = (num2 as usize) * (gd as usize) * (gs as usize) + (gf * gs as usize);
        for gff in 0..gs as usize {
            let a = cxx2.wrapping_sub(gff as usize); /* wraps like word */
            let v = unsafe { aw.add(a).read() };
            if v == col as u8 {
                unsafe { la_mut.add(gff).write(*av.add(cxx3 + gff)) };
            } else {
                unsafe { la_mut.add(gff).write(v) };
            }
        }
        unsafe { write_linepos(gx, (gf as c_uint) + gy, gd, la) };
    }
}

/* putseg2_ar(gx,gy,gd,gs,num,col,aw) -- C-C stand-in for the Pascal
putseg2xms(handles[4],...) (ANIMING.PAS:426): reads the sprite from the
g_handle4 stand-in table <aw>, skipping transparent colour col.
PORTED TO engine_cc. Used by cc_put_obj_sprite / HUD. Rust
mirror of engine.c's extern putseg2_ar. */
#[no_mangle]
pub unsafe extern "C" fn putseg2_ar(
    gx: c_uint,
    gy: c_uint,
    gd: c_uint,
    gs: c_uint,
    num: c_uint,
    col: c_uint,
    aw: *mut u8,
) {
    let cxx = (num as usize) * (gd as usize) * (gs as usize); /* word wrap */
    let la: *const u8 = ptr::addr_of!(lajna) as *const u8;
    let la_mut: *mut u8 = ptr::addr_of_mut!(lajna) as *mut u8;
    for gf in 0..gs as usize {
        unsafe { read_linepos(gx, (gf as c_uint) + gy, gd, la_mut) };
        for gff in 0..gd as usize {
            let idx = (cxx + (gf * gs as usize)) + gff;
            let src = unsafe { aw.add(idx).read() };
            if src != col as u8 {
                unsafe { la_mut.add(gff).write(src) };
            }
        }
        unsafe { write_linepos(gx, (gf as c_uint) + gy, gd, la) };
    }
}

/* getcol(gx,gy,num,am):word -- zoberie farbu z pola.  PORTED TO engine_cc
 *. Tile-colour fetch used by po / po3. Rust mirror of
 * engine.c's extern getcol. */
#[no_mangle]
pub unsafe extern "C" fn getcol(gx: c_uint, gy: c_uint, num: c_uint, am: *mut u8) -> c_uint {
    if num == 0 {
        return 13;
    }
    let gxv = gx % 16; /* dec_down */
    let gyv = gy % 16; /* dec_down */
    let idx = 256 * (num as usize) + (gyv as usize) * 16 + (gxv as usize);
    unsafe { *am.add(idx) as c_uint }
}

/* cc_ar() -- return the character-sprite table (^long_panak).  PORTED TO
 * engine_cc. Rust mirror of engine.c's extern cc_ar. */
#[no_mangle]
pub unsafe extern "C" fn cc_ar() -> *mut u8 {
    ptr::addr_of!(ar) as *mut u8
}

// ---------------------------------------------------------------------------
// FRAME-COMPOSITING PRIMITIVES.
//
// Drawn by draw_state() in render order: the bottom-HUD help lines, the
// st.mie grid (print_texture), the room objects, the panak avatar +
// parachute, the HUD bar, then fb_expand().  These five build the final
// frame that fb_expand() turns into frame_rgb.  They reuse the PORTED
// read_linepos / write_linepos / putseg2, so they split out on their own.
// ---------------------------------------------------------------------------

// help_line1 -- fill the first bottom-HUD help line (lajna=1).
#[no_mangle]
pub unsafe extern "C" fn help_line1() {
    let la: *mut u8 = ptr::addr_of_mut!(lajna) as *mut u8;
    for f in 0..=250usize {
        unsafe { la.add(f).write(1u8) };
    }
    for f in 1..=3usize {
        unsafe { write_linepos(40, 428 + f as c_uint, 250, la) };
    }
}

// help_line2 -- fill the second bottom-HUD help line (lajna=197).
#[no_mangle]
pub unsafe extern "C" fn help_line2() {
    let la: *mut u8 = ptr::addr_of_mut!(lajna) as *mut u8;
    for f in 0..=250usize {
        unsafe { la.add(f).write(197u8) };
    }
    for f in 1..=3usize {
        unsafe { write_linepos(350, 428 + f as c_uint, 250, la) };
    }
}

// fb_expand -- expand the 8-bit back buffer to the 24-bit frame_rgb the
// parity harness captures (frame_rgb[i*3+0..2] = palx[video_buffer[i]]).
#[no_mangle]
pub unsafe extern "C" fn fb_expand() {
    // PERF (no_std / ESP32-S31 embedded): frame_rgb is NEVER read on the
    // embedded target -- the scan-out blit (blit_engine_frame in
    // siriel-embedded/src/bin/main.rs) expands video_buffer+palx straight to
    // RGB565 for the LCD.  Writing the ~900 KB frame_rgb buffer every frame
    // (draw_state calls fb_expand once per frame) was pure wasted PSRAM
    // traffic and a real gameplay-slowdown contributor.  Skip it entirely
    // under no_std; the desktop/std parity harness still needs the real
    // expansion (frame_rgb is its capture surface), so gate on the feature.
    if cfg!(feature = "no_std") {
        return;
    }
    let vb: *const u8 = ptr::addr_of!(video_buffer) as *const u8;
    let pal: *const TPalette = ptr::addr_of!(palx[0]) as *const TPalette;
    let fr: *mut u8 = ptr::addr_of_mut!(frame_rgb) as *mut u8;
    for i in 0..(VB_W * VB_H) {
        let idx = *vb.add(i) as usize;
        let p = unsafe { *pal.add(idx) };
        let pp = i * 3;
        unsafe {
            *fr.add(pp) = p.r;
            *fr.add(pp + 1) = p.v;
            *fr.add(pp + 2) = p.b;
        }
    }
}

// draw_panak -- redraw the panak avatar via putseg2 (PORTED).
#[no_mangle]
pub unsafe extern "C" fn draw_panak() {
    putseg2(
        rd!(si_x) as c_uint + rd!(px) as c_uint,
        rd!(si_y) as c_uint + rd!(py) as c_uint,
        rd!(resx),
        rd!(resy),
        rd!(poloha) as c_uint,
        13,
        cc_ar(),
    );
}

// draw_padak -- redraw the parachute above the panak via putseg2 (PORTED).
// Drawn after draw_panak so it stays on top (transparent colour 13).
#[no_mangle]
pub unsafe extern "C" fn draw_padak() {
    if rd!(padak_pose) >= 36 {
        putseg2(
            (rd!(si_x) as c_uint + 2) as c_ushort as c_uint,
            (rd!(si_y) as c_uint - 14) as c_ushort as c_uint,
            rd!(resx),
            rd!(resy),
            rd!(padak_pose) as c_uint,
            13,
            cc_ar(),
        );
    }
}

// ---------------------------------------------------------------------------
// TEXT-DRAW HELPERS.
//
// The JxGRAF scaled-glyph core the intro / menu text path calls.  These
// mirror the Pascal printzoom2 / print_zoom_shadow / norm_it.  printzoom2 is
// private (static) -- only print_zoom_shadow calls it.  print_zoom_shadow /
// norm_it are extern (menu.c drives them via fb_draw.h).  Verbatim mirrors of
// engine.c's bodies.
// ---------------------------------------------------------------------------

// printzoom2(bitmap,var x,y,s,textcolor,zoomx,zoomy) -- JxGRAF.PAS.  Render ONE
// glyph (a single char, as print_zoom_shadow passes it) as scaled rectangles
// via cc_rectangle2.  Private (static) in engine.c; only print_zoom_shadow
// calls it.  `px` is the Pascal `var x` -- the trailing advance propagates
// back to the caller.  Rust mirror of engine.c's printzoom2.
unsafe fn printzoom2(
    s: *const c_char,
    pxp: *mut c_int,
    y: c_int,
    textcolor: u8,
    zoomx: c_int,
    zoomy: c_int,
) {
    let s = unsafe { core::ffi::CStr::from_ptr(s) }.to_bytes();
    let cdx = rd!(CharDX);
    let cdy = rd!(CharDY);
    if cdx == 0 {
        return;
    } /* Font==NIL guard */
    // Faithful to C: 1 + ((CDX - 1) >> 3)  (shift binds looser than + in Rust,
    // so the inner parens are required).
    let byte_range = 1 + ((cdx - 1) >> 3);
    let pos = rd!(posuv);
    let fk: &[u8; 4097] = unsafe { &*ptr::addr_of!(fontik) };
    let mut b: u8 = 0;
    let mut lsign: c_int = 0;
    let len = s.len();
    for c in 1..=len {
        // (unsigned char)s[c-1] + posuv, then *ByteRange*CDY - 1, all u32.
        let byte = s[c - 1] as i32;
        let mut index = ((byte + pos) as u32) * byte_range as u32 * cdy as u32 - 1u32;
        let yy = y;
        for n in 0..cdy {
            for h in 0..cdx {
                if h & 7 == 0 {
                    index += 1;
                    b = if index <= 4096 { fk[index as usize] } else { 0 };
                }
                if b >= 128 {
                    let x0 = unsafe { pxp.read() } + (h + (c - 1) as c_int * cdx) * zoomx;
                    unsafe {
                        cc_rectangle2(x0, yy + n * zoomy, zoomx + 1, zoomy, textcolor);
                    }
                    if h > lsign {
                        lsign = h;
                    } /* widest lit column drives the trailing advance */
                }
                b = b << 1;
            }
        }
    }
    // Pascal: if s<>' ' then x:=x+(lsign+3)*zoomx-chardx  (strcmp(s," ")!=0).
    if s.len() != 1 || s[0] != b' ' {
        unsafe {
            pxp.write(unsafe { pxp.read() } + (lsign + 3) * zoomx - cdx);
        }
    }
}

// print_zoom_shadow(bitmap,x,y,s,textcolor,zoomx,zoomy,px,py,col) -- JxGRAF.PAS.
// Draws each glyph twice: a shadow at (x+px,y+py) in `col` and the main glyph
// at (x,y) in `textcolor`, both scaled by zoomx/zoomy.  extern (fb_draw.h).
// Rust mirror of engine.c's print_zoom_shadow.
#[no_mangle]
pub unsafe extern "C" fn print_zoom_shadow(
    mut x: c_int,
    y: c_int,
    s: *const c_char,
    textcolor: u8,
    zoomx: c_int,
    zoomy: c_int,
    ppx: c_int,
    ppy: c_int,
    col: u8,
) {
    let s = unsafe { core::ffi::CStr::from_ptr(s) }.to_bytes();
    let mut xx = x + ppx;
    let yy = y + ppy;
    let len = s.len();
    let mut one = [0u8; 2];
    for f in 0..len {
        one[0] = s[f];
        one[1] = 0;
        let one_ptr = one.as_ptr() as *const c_char;
        unsafe {
            printzoom2(one_ptr, &mut xx, yy, col, zoomx, zoomy);
        }
        unsafe {
            printzoom2(one_ptr, &mut x, y, textcolor, zoomx, zoomy);
        }
        x += rd!(CharDX);
        xx += rd!(CharDX);
    }
}

// norm_it(mex) -- GAME.INC: print a menu item with the shadow scaling
// (textcolor=9, zoomx=2, zoomy=2, shadow offset (3,3), shadow col=0).  extern
// (fb_draw.h).  Rust mirror of engine.c's norm_it.
#[no_mangle]
pub unsafe extern "C" fn norm_it(meno: *const c_char, mx: c_int, my: c_int) {
    print_zoom_shadow(mx, my, meno, 9, 2, 2, 3, 3, 0);
}

// =====================================================================
// GIF/LZW DECODER CLUSTER. Ported verbatim from engine.c.
//
//   cc_draw_gif_block_dat -- the BLOCKX.PAS:416 Jx1/LZW GIF decoder.
//     extern (engine.c's cc_load_pohyby / cc_load_frame call it), so it is
//     a #[no_mangle] export here and a plain extern decl in engine.c.
//   cc_draw_gif_block   -- MAIN.DAT convenience wrapper.  Private (static
//     in engine.c); only cc_draw_gif_block_pub calls it.
//   cc_draw_gif_block_pub -- PUBLIC wrapper so menu.c can call
//     draw_gif_block(screen, input_file, 'GLOGO', 460, 100, palx).  extern.
//   draw_it             -- LOAD235.PAS draw_it (GAME.INC's entry point).
//     extern (fb_draw.h).  Rust mirror of engine.c's draw_it.
//   cc_dump_gif_block_dat -- DEBUG helper: decode + fb_expand + PPM dump.
//     extern (fb_draw.h).  Rust mirror of engine.c's cc_dump_gif_block_dat.
//
// cc_getpixel / cc_write_linepos / wordmasktable / inctable / starttable are
// `static` in engine.c, so the Rust copy carries its OWN (private) copies.
// death_color is the engine.c extern static (rd! via the extern "C" block).
// =====================================================================

// wordmasktable / inctable / starttable -- the static tables the decoder
// indexes. Byte-identical to engine.c's `static const` arrays.
const WORDMASKTABLE: [u16; 16] = [
    0x0000, 0x0001, 0x0003, 0x0007, 0x000F, 0x001F, 0x003F, 0x007F, 0x00FF, 0x01FF, 0x03FF, 0x07FF,
    0x0FFF, 0x1FFF, 0x3FFF, 0x7FFF,
];
const INCTABLE: [i32; 5] = [8, 8, 4, 2, 0];
const STARTTABLE: [i32; 5] = [0, 4, 2, 1, 0];

// cc_getpixel -- JxGRAF.getpixel.  Private (static) mirror of engine.c.
unsafe fn cc_getpixel(x: c_int, y: c_int) -> u8 {
    if x >= 0 && y >= 0 && (x as usize) < VB_W && (y as usize) < VB_H {
        rd!(video_buffer)[(y as usize) * VB_W + (x as usize)]
    } else {
        0
    }
}

// cc_write_linepos -- flush a decoded scanline via fb_vput.  Private
// (static) mirror of engine.c.
unsafe fn cc_write_linepos(line: *const u8, x: c_int, y: c_int, number: c_int) {
    let mut i = 0;
    while i < number {
        let b = ptr::addr_of!(*line).add(i as usize).read();
        fb_vput(x + i, y, b);
        i += 1;
    }
}

// cc_draw_gif_block_dat -- BLOCKX.PAS:416 Jx1/LZW GIF decoder.  extern.
// Rust mirror of engine.c's cc_draw_gif_block_dat. The GIF_GET
// macro becomes a closure over the sequential read position `pos`; the C
// `goto done` becomes `break 'decode`.  Vecs auto-free in place of free().
#[no_mangle]
pub unsafe extern "C" fn cc_draw_gif_block_dat(
    dat: *const c_char,
    kluc: *const c_char,
    fromx: c_int,
    fromy: c_int,
) {
    // ---- the DAT block + sequential read position -------------------
    let blksz = dat_block_size(dat, kluc);
    if blksz <= 0 {
        return;
    }
    let mut block: Vec<u8> = vec![0u8; blksz as usize];
    if dat_load_array(dat, kluc, block.as_mut_ptr(), blksz) < blksz {
        return; /* free(block); return; */
    }
    let mut workspace1: Vec<u8> = vec![0u8; 4096]; /* thashbyte[4096] */
    let mut workspace2: Vec<u8> = vec![0u8; 4096];
    let mut workspace3: Vec<i32> = vec![0; 4096]; /* thashword[4096] */
    let mut gif_block: [u8; 256] = [0; 256];
    let mut line_gif: [u8; 1024] = [0; 1024];
    let mut gif_header: [u8; 13] = [0; 13];
    let mut loc_pal: [u8; 768] = [0; 768];

    // LZW / image state (declared at function scope so the DBG print below
    // can read them, exactly like the C `done:` label's scope).
    let mut gif_error: i32 = 0;
    let mut interlaced: bool = false;
    let mut image_width: i32 = 0;
    let mut image_height: i32 = 0;
    let mut line_nb: i32 = 0;
    let mut currentx: i32 = 0;
    let mut byt: i32 = 0;
    let mut pixcount: i32 = 0;
    let mut ch: u8 = 0;

    // GIF_GET(dst,nb): read nb bytes from block+pos into dst.  Mirrors
    // BLOCKX.get (returns false on a short read, like ioresult<>0).
    let block_ptr = block.as_ptr();
    let mut pos: usize = 0;
    let mut gif_get = |dst: *mut u8, nb: usize| -> bool {
        if pos + nb > blksz as usize {
            false
        } else {
            unsafe {
                ptr::copy_nonoverlapping(block_ptr.add(pos), dst, nb);
            }
            pos += nb;
            true
        }
    };

    // ---- header ------------------------------------------------------
    'decode: {
        if !gif_get(gif_header.as_mut_ptr(), 13) {
            break 'decode;
        }
        /* signature must be 'GIF' or 'Jx1' */
        if !((gif_header[0] == b'G' && gif_header[1] == b'I' && gif_header[2] == b'F')
            || (gif_header[0] == b'J' && gif_header[1] == b'x' && gif_header[2] == b'1'))
        {
            break 'decode;
        }

        {
            let flg = gif_header[10] as i32;
            let color_bits = (flg & 7) + 1;
            if flg & 128 != 0 {
                /* global palette present */
                if !gif_get(loc_pal.as_mut_ptr(), (3 * (1 << color_bits)) as usize) {
                    break 'decode;
                }
            }
        }

        // Block loop (BLOCKX: While (ch=',') or (ch='!') or (ch=#0)).  Walks
        // the image-data-separators ',' (each followed by a 9-byte packed
        // ImageBlock) and any '!' extensions, until the image block.
        loop {
            let mut iblock: [u8; 9] = [0; 9];
            let mut ibflags: u8 = 0;

            if !gif_get(&mut ch as *mut u8 as *mut u8, 1) {
                break 'decode;
            }

            if ch == b'!' {
                /* SkipExtension */
                let mut ext: u8 = 0;
                let mut sk: u8 = 0;
                if !gif_get(&mut ext as *mut u8 as *mut u8, 1) {
                    break 'decode;
                }
                match ext {
                    0x01 => {
                        /* graphic extension */
                        let mut gbuf: [u8; 13] = [0; 13];
                        if !gif_get(gbuf.as_mut_ptr(), 13) {
                            break 'decode;
                        }
                        if !gif_get(&mut sk as *mut u8 as *mut u8, 1) {
                            break 'decode;
                        }
                        while sk > 0 {
                            let mut eb: [u8; 256] = [0; 256];
                            let mut nn: usize = sk as usize;
                            if nn > 256 {
                                nn = 256;
                            }
                            if !gif_get(eb.as_mut_ptr(), nn) {
                                break 'decode;
                            }
                            if !gif_get(&mut sk as *mut u8 as *mut u8, 1) {
                                break 'decode;
                            }
                        }
                    }
                    0xf9 => {
                        let mut gbuf: [u8; 6] = [0; 6];
                        if !gif_get(gbuf.as_mut_ptr(), 6) {
                            break 'decode;
                        }
                    }
                    0xfe => {
                        let mut sk2: u8 = 0;
                        let mut eb: [u8; 256] = [0; 256];
                        if !gif_get(&mut sk2 as *mut u8 as *mut u8, 1) {
                            break 'decode;
                        }
                        while sk2 > 0 {
                            let mut nn: usize = sk2 as usize;
                            if nn > 256 {
                                nn = 256;
                            }
                            if !gif_get(eb.as_mut_ptr(), nn) {
                                break 'decode;
                            }
                            if !gif_get(&mut sk2 as *mut u8 as *mut u8, 1) {
                                break 'decode;
                            }
                        }
                    }
                    0xff => {
                        let mut gbuf: [u8; 12] = [0; 12];
                        if !gif_get(gbuf.as_mut_ptr(), 12) {
                            break 'decode;
                        }
                        if !gif_get(&mut sk as *mut u8 as *mut u8, 1) {
                            break 'decode;
                        }
                        while sk > 0 {
                            let mut eb: [u8; 256] = [0; 256];
                            let mut nn: usize = sk as usize;
                            if nn > 256 {
                                nn = 256;
                            }
                            if !gif_get(eb.as_mut_ptr(), nn) {
                                break 'decode;
                            }
                            if !gif_get(&mut sk as *mut u8 as *mut u8, 1) {
                                break 'decode;
                            }
                        }
                    }
                    _ => {
                        let mut sk3: u8 = 0;
                        let mut eb: [u8; 256] = [0; 256];
                        if !gif_get(&mut sk3 as *mut u8 as *mut u8, 1) {
                            break 'decode;
                        }
                        let mut nn: usize = sk3 as usize;
                        if nn > 256 {
                            nn = 256;
                        }
                        if nn != 0 {
                            if !gif_get(eb.as_mut_ptr(), nn) {
                                break 'decode;
                            }
                        }
                    }
                }
                continue;
            }

            if ch != b',' {
                continue;
            } /* ch==#0 (or other): no-op, loop */

            // ',' : Get(ImageBlock,9).
            if !gif_get(iblock.as_mut_ptr(), 9) {
                break 'decode;
            }
            // ImageBlock = {Left,Top,Width,Height:Word; flags:Byte}.
            image_width = (iblock[4] as i32) | ((iblock[5] as i32) << 8);
            image_height = (iblock[6] as i32) | ((iblock[7] as i32) << 8);
            ibflags = iblock[8];
            if ibflags & 0x80 != 0 {
                /* local colour table */
                let cb2 = (ibflags & 0x07) as i32 + 1;
                if !gif_get(loc_pal.as_mut_ptr(), (3 * (1 << cb2)) as usize) {
                    break 'decode;
                }
            }
            interlaced = (ibflags & 0x40) != 0;
            // c:=0; Get(c,1); the compression bits feed the LZW decode.
            if !gif_get(&mut ch as *mut u8 as *mut u8, 1) {
                break 'decode;
            }
            break; /* single-frame image found */
        }

        // UnpackImage(bitmap, bits) -- flattened LZW decode.  All state is
        // local exactly as the nested GetBlock/UnpackImage procedures share it.
        {
            let bits = ch as i32; /* compression bits */
            let bits2 = 1 << bits;
            let mut nextcode = bits2 + 2;
            let mut codesize = bits + 1;
            let mut codesize2 = 1 << codesize; /* recomputed below as codesize grows, mirroring C */
            let mut oldcode: i32 = -1;
            let mut oldtoken: i32 = -1;
            let mut p: usize = 0;
            let mut q: usize = 0;
            let mut bitsleft: i32 = 8;
            let mut pass: i32 = 0;

            loop {
                if bitsleft == 8 {
                    p += 1;
                    if p >= q {
                        let mut blocksize: i32 = 0;
                        if !gif_get(&mut blocksize as *mut i32 as *mut u8, 1) {
                            gif_error = 1;
                            break;
                        }
                        if blocksize <= 0 {
                            gif_error = 1;
                            break;
                        }
                        p = 0;
                        if !gif_get(gif_block.as_mut_ptr(), blocksize as usize) {
                            gif_error = 1;
                            break;
                        }
                        q = blocksize as usize;
                    }
                    bitsleft = 0;
                }
                let mut thiscode: i32 = gif_block[p] as i32;
                let mut currentcode = codesize + bitsleft;
                if currentcode <= 8 {
                    gif_block[p] = (gif_block[p] as u32 >> codesize as u32) as u8;
                    bitsleft = currentcode;
                } else {
                    p += 1;
                    if p >= q {
                        let mut blocksize: i32 = 0;
                        if !gif_get(&mut blocksize as *mut i32 as *mut u8, 1) {
                            gif_error = 1;
                            break;
                        }
                        if blocksize <= 0 {
                            gif_error = 1;
                            break;
                        }
                        p = 0;
                        if !gif_get(gif_block.as_mut_ptr(), blocksize as usize) {
                            gif_error = 1;
                            break;
                        }
                        q = blocksize as usize;
                    }
                    thiscode = thiscode | ((gif_block[p] as i32) << (8 - bitsleft));
                    if currentcode <= 16 {
                        bitsleft = currentcode - 8;
                    } else {
                        p += 1;
                        if p >= q {
                            let mut blocksize: i32 = 0;
                            if !gif_get(&mut blocksize as *mut i32 as *mut u8, 1) {
                                gif_error = 1;
                                break;
                            }
                            if blocksize <= 0 {
                                gif_error = 1;
                                break;
                            }
                            p = 0;
                            if !gif_get(gif_block.as_mut_ptr(), blocksize as usize) {
                                gif_error = 1;
                                break;
                            }
                            q = blocksize as usize;
                        }
                        thiscode = thiscode | ((gif_block[p] as i32) << (16 - bitsleft));
                        bitsleft = currentcode - 16;
                    }
                    gif_block[p] = (gif_block[p] as u32 >> bitsleft as u32) as u8;
                }
                thiscode &= WORDMASKTABLE[codesize as usize] as i32;
                currentcode = thiscode;
                if thiscode == bits2 + 1 {
                    break;
                } /* clear code */
                if thiscode > nextcode {
                    gif_error = 1;
                    break;
                }
                if thiscode == bits2 {
                    /* reset code */
                    nextcode = bits2 + 2;
                    codesize = bits + 1;
                    codesize2 = 1 << codesize; /* engine_cc.c:4296 — was missing here:
                                                * without the refresh, codesize2 stays stale after a reset
                                                * code, codesize grows at the wrong time, the bit stream
                                                * desyncs and `thiscode > nextcode` aborts the decode —
                                                * small blocks (GLOGO) survive, big ones (GTREEP 640x480)
                                                * only decode partially (~1/8) or not at all. */
                    oldtoken = -1;
                    oldcode = -1;
                    continue;
                }
                let mut u: usize = 0;
                if thiscode == nextcode {
                    if oldcode == -1 {
                        gif_error = 1;
                        break;
                    }
                    workspace1[u] = oldtoken as u8;
                    u += 1;
                    thiscode = oldcode;
                }
                while thiscode >= bits2 {
                    workspace1[u] = workspace2[thiscode as usize];
                    u += 1;
                    thiscode = workspace3[thiscode as usize];
                }
                oldtoken = thiscode;

                loop {
                    /* put(thiscode,1) with death_color recycle */
                    let mut val = thiscode;
                    if val == (rd!(death_color) as i32) {
                        val = cc_getpixel(fromx + currentx, fromy + line_nb) as i32;
                    }
                    line_gif[currentx as usize] = val as u8;
                    pixcount += 1;
                    currentx += 1;
                    if currentx >= image_width {
                        cc_write_linepos(line_gif.as_ptr(), fromx, fromy + line_nb, image_width);
                        currentx = 0;
                    }
                    byt += 1;
                    if byt >= image_width {
                        byt = 0;
                        if interlaced {
                            line_nb += INCTABLE[pass as usize];
                            if line_nb >= image_height {
                                pass += 1;
                                line_nb = STARTTABLE[pass as usize];
                            }
                        } else {
                            line_nb += 1;
                        }
                    }
                    if u <= 0 {
                        break;
                    }
                    u -= 1;
                    thiscode = workspace1[u] as i32;
                }
                if (nextcode < 4096) && (oldcode != -1) {
                    workspace3[nextcode as usize] = oldcode;
                    workspace2[nextcode as usize] = oldtoken as u8;
                    nextcode += 1;
                    if (nextcode >= codesize2) && (codesize < 12) {
                        codesize += 1;
                        codesize2 = 1 << codesize; /* mirror C: refresh codesize2 as it grows */
                    }
                }
                oldcode = currentcode;
            }
        }
    }
}

// cc_draw_gif_block -- MAIN.DAT convenience wrapper.  Private (static in
// engine.c); only cc_draw_gif_block_pub calls it.  Rust mirror.
//
// NOTE on the `dat` pointer: like the `kluc` in show_intro_page (menu.rs),
// a bare `"MAIN.DAT".as_ptr()` is NOT reliably NUL-terminated in the Rust
// .rodata layout -- the `&str` literal can be placed by the compiler
// immediately next to the following literal (e.g. a WAV header string) with
// no terminator, so the C DAT reader reads e.g. "MAIN.DATIFFWAVEfmt data."
// and the 8-byte key match fails, making cc_draw_gif_block_dat bail out
// (blksz<=0) and draw nothing.  We therefore hand it an explicit NUL-
// terminated, 8-byte key buffer.
const MAIN_DAT_KEY: [c_char; 9] = [
    b'M' as c_char,
    b'A' as c_char,
    b'I' as c_char,
    b'N' as c_char,
    b'.' as c_char,
    b'D' as c_char,
    b'A' as c_char,
    b'T' as c_char,
    0,
];

unsafe fn cc_draw_gif_block(kluc: *const c_char, fromx: c_int, fromy: c_int) {
    cc_draw_gif_block_dat(MAIN_DAT_KEY.as_ptr() as *const c_char, kluc, fromx, fromy);
}

// cc_draw_gif_block_pub -- PUBLIC wrapper so menu.c can call draw_gif_block
// (screen, input_file, 'GLOGO', 460, 100, palx) exactly as GAME.INC does.
// extern.  Rust mirror of engine.c's cc_draw_gif_block_pub.
#[no_mangle]
pub unsafe extern "C" fn cc_draw_gif_block_pub(kluc: *const c_char, fromx: c_int, fromy: c_int) {
    cc_draw_gif_block_dat(MAIN_DAT_KEY.as_ptr() as *const c_char, kluc, fromx, fromy);
}

// draw_it(name,x,y) -- LOAD235.PAS draw_it (the one GAME.INC uses).  extern
// (fb_draw.h).  Rust mirror of engine.c's draw_it: strip a leading '>' then
// decode from g_level_dat via cc_draw_gif_block_dat.
#[no_mangle]
pub unsafe extern "C" fn draw_it(name: *const c_char, x: c_int, y: c_int) {
    if !name.is_null() {
        let first = ptr::addr_of!(*name).read() as u8;
        if first != 0 {
            let mut kluc = name;
            if first == b'>' {
                kluc = name.add(1); /* out_string: strip leading '>' */
            }
            // g_level_dat is the game DAT (the Pascal zvukovy_subor).
            cc_draw_gif_block_dat(rd!(g_level_dat), kluc, x, y);
        }
    }
    let _ = (x, y);
}

// cc_dump_gif_block_dat -- DEBUG helper: decode the Jx1 block <kluc> from DAT
// <dat> into the 8-bit framebuffer at (0,0), fb_expand() to 24-bit, and write
// the palx-expanded image to <ppm>.  extern (fb_draw.h).  Rust mirror.
#[no_mangle]
pub unsafe extern "C" fn cc_dump_gif_block_dat(
    dat: *const c_char,
    kluc: *const c_char,
    ppm: *const c_char,
) {
    cc_clear_bitmap();
    cc_draw_gif_block_dat(dat, kluc, 0, 0);
    fb_expand();
    // PPM dump — std-only harness hook (no fs under no_std).
    #[cfg(not(feature = "no_std"))]
    {
        let path = unsafe { core::ffi::CStr::from_ptr(ppm) }
            .to_str()
            .unwrap_or("");
        if let Ok(mut f) = std::fs::File::create(path) {
            use std::io::Write;
            let _ = f.write_all(b"P6\n640 480\n255\n");
            let mut buf: Vec<u8> = Vec::with_capacity(640 * 480 * 3);
            for y in 0..480 {
                for x in 0..640 {
                    let p = (y * 640 + x) * 3;
                    let r = ptr::addr_of!(frame_rgb[p + 0]).read();
                    let g = ptr::addr_of!(frame_rgb[p + 1]).read();
                    let b = ptr::addr_of!(frame_rgb[p + 2]).read();
                    buf.push(r);
                    buf.push(g);
                    buf.push(b);
                }
            }
            let _ = f.write_all(&buf);
        }
    }
    let _ = (dat, kluc, ppm);
}

/* cc_draw_menu_frame(x,y,dx,dy) -- old_frame.draw: border + interior fill for
 * a dialog box (the level-selector box, the Quit? Yes/No box, ...).  PORTED TO
 * engine_cc. #[no_mangle] extern; game_menu_*.c / menu.c call it.
 * Rust mirror of engine.c's copy.
 *
 * Mirrors draw_PO: cc_rectangle2 fill first, then the 8 border tiles read the
 * GLIST tiles cc_load_frame() carved into g_frame -- corners 0/2/5/7, edges
 * 1/6 (top/bottom), 3/4 (left/right).  g_frame_sx/sy are the tile pitch; the
 * box is a (dx+2) x (dy+2) tile grid. */
#[no_mangle]
pub unsafe extern "C" fn cc_draw_menu_frame(x: c_int, y: c_int, dx: c_int, dy: c_int) {
    let p1x: c_uint = x as c_uint;
    let p1y: c_uint = y as c_uint;
    let p2x: c_uint = dx as c_uint + 2; /* AP2.x = dx + 2 */
    let p2y: c_uint = dy as c_uint + 2; /* AP2.y = dy + 2 */
    /* rectangle2(screen, P1+size, (P2-2)*size, fill) -- unsigned, cast to int
     * exactly as the C does when passing the c_int cc_rectangle2 args. */
    cc_rectangle2(
        (p1x + rd!(g_frame_sx)) as c_int,
        (p1y + rd!(g_frame_sy)) as c_int,
        ((p2x - 2) * rd!(g_frame_sx)) as c_int,
        ((p2y - 2) * rd!(g_frame_sy)) as c_int,
        rd!(g_frame_fill),
    );
    let gsx = rd!(g_frame_sx);
    let gsy = rd!(g_frame_sy);
    let gf = ptr::addr_of_mut!(g_frame) as *mut u8;
    /* corners: 0 TL, 2 TR, 5 BL, 7 BR */
    putseg2(p1x, p1y, gsx, gsy, 0, 13, gf);
    putseg2(p1x + (p2x - 1) * gsx, p1y, gsx, gsy, 2, 13, gf);
    putseg2(p1x, p1y + (p2y - 1) * gsy, gsx, gsy, 5, 13, gf);
    putseg2(
        p1x + (p2x - 1) * gsx,
        p1y + (p2y - 1) * gsy,
        gsx,
        gsy,
        7,
        13,
        gf,
    );
    /* top/bottom edges: 1 top, 6 bottom */
    let mut f: c_uint = 1;
    while f <= p2x - 2 {
        putseg2(p1x + f * gsx, p1y, gsx, gsy, 1, 13, gf);
        putseg2(p1x + f * gsx, p1y + (p2y - 1) * gsy, gsx, gsy, 6, 13, gf);
        f += 1;
    }
    /* left/right edges: 3 left, 4 right */
    let mut f: c_uint = 1;
    while f <= p2y - 2 {
        putseg2(p1x, p1y + f * gsy, gsx, gsy, 3, 13, gf);
        putseg2(p1x + (p2x - 1) * gsx, p1y + f * gsy, gsx, gsy, 4, 13, gf);
        f += 1;
    }
}
