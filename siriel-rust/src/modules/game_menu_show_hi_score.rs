//! game_menu_show_hi_score — port of `siriel-c/src/c/game_menu_show_hi_score.c`:
//! the high-score table sub-menu (GAME.INC `show_hi_score_init` /
//! `show_hi_score_step`), engine state 41.
//!
//! Paints the hi-score table (banda^[1..10]) — a decorated box with a
//! centred "Hi-scores" title and 10 rows (rank + name + score) — and
//! dismisses on Enter / Space / ESC.  It is the smallest remaining
//! game_menu sub-menu: draw-the-table-then-wait, no cursor, no result.
//!
//! This is a SPLIT-OUT of show_hi_score from `game_menu.c` so it can be
//! ported to Rust as its own module (game_menu_show_hi_score) one file at
//! a time, without disturbing the other sub-menus that stay in
//! `game_menu.c`.
//!
//! FAITHFULNESS CONTRACT
//!   * `game_menu_show_hi_score.c` is the reference.  The table must be
//!     painted exactly as the C `show_hi_score_init` does (border + title
//!     + 10 rows) and dismissed on the same keys, so engine.c state 41
//!     observes show_hi_score_done() / hi_score_init_done() via the
//!     accessor pair; the transition back to the intro menu (state 10)
//!     is unchanged.
//!   * The rows are drawn with `fb_vstr_nobg` (print_normal: lit pixels
//!     only, transparent background) so the GLIST frame interior shows
//!     through the glyphs — mirroring the C `printx`/`prints` semantics.
//!
//! ARCHITECTURE
//!   * The build is MODULE-level: `rust=[...,"game_menu_show_hi_score"]`
//!     drops the ENTIRE game_menu_show_hi_score.c from the ref lib, so ALL
//!     its exports must be provided by Rust. `game_menu.c` (select_level /
//!     password / ...) is still C and keeps its own statics; this file
//!     keeps its own (`hs_started` / `hs_done`). Internal linkage per
//!     translation unit => no symbol clash.
//!   * The whole module is gated by `#![cfg(rust_game_menu_show_hi_score)]`:
//!     when the module is still C, this file is inert and the C symbols win.

#![cfg(rust_game_menu_show_hi_score)]
#![allow(dead_code)]
#![allow(unused)]
#![allow(non_upper_case_globals)]

use core::ffi::CStr;
use core::ffi::{c_char, c_int, c_ushort};
use core::ptr;

// no_std seam: alloc-backed helpers.
#[cfg(feature = "no_std")]
use alloc::{format, string::ToString};

// ---- shared symbols (provided by engine.c / sound.c / fb_draw) --------
// Declared `extern "C"` so this links whether load235 is Rust or C, and
// regardless of which of these game_menu sub-menus is currently ported.
extern "C" {
    pub static mut g_ja: u8;

    // TX(ja,n) == g_tx[(ja)-1][(n)-1]  (siriel.h).
    pub static g_tx: [[[u8; 21]; 27]; 2];

    // The config record (siriel.h t_config).  Only zvukovy_subor /
    // snd_acces are read here, but the full layout is replicated so the
    // field offsets are correct.
    #[allow(private_interfaces)]
    pub static mut g_cfg: t_config;

    // The hi-score table banda^[1..10] (siriel.h t_hraci[11]).
    #[allow(private_interfaces)]
    pub static g_hraci: [t_hraci; 11];

    // fb_draw (fb_draw.h).
    pub fn cc_draw_menu_frame(x: c_int, y: c_int, dx: c_int, dy: c_int);
    pub fn fb_vstr_nobg(x: c_int, y: c_int, s: *const c_char, col: u8);
    pub fn fb_expand();

    // engine_last_key(): the pending DOS key word this tick (engine.c).
    pub fn engine_last_key() -> c_ushort;

    // sound (sound module).
    pub fn reload_sound(num: c_int, datfile: *const c_char, meno_hlavy: *const c_char);
    pub fn pust(snd: c_int);
}

// ---- constants --------------------------------------------------------
// CHARDX: the 8px DAT FMOD font tile advance (siriel.h / fb_draw.h).
const CHARDX: c_int = 8;
// FBW: framebuffer width (fb_shm.h / game_menu.c).
const FBW: c_int = 640;

// DOS key words (JXVAR.PAS) used by the table dismiss.  0x3920 is the Space
// key word (scan 0x39 + code 0x20).
const KB_ESC: c_ushort = 0x011b;
const KB_ENTER: c_ushort = 0x1c0d;
const KB_SPACE: c_ushort = 0x3920;

// ---- t_hraci (siriel.h: { u8 len; char buf[12]; int score; }) ----------
#[repr(C)]
#[derive(Copy, Clone)]
struct t_hraci {
    len: u8,
    buf: [u8; 12],
    score: c_int,
}

// ---- t_config (siriel.h) -- full layout so field offsets match --------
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
    timer: c_ushort,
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
    inicializacna_pauza: c_ushort,
    snd_fireball: [u8; 12],
    snd_fir: [u8; 12],
    use_joystick: c_int,
    font: [u8; 16],
    snd_change: [u8; 12],
    scan_x1: u8,
    scan_x2: u8,
    scan_y1: u8,
    scan_y2: u8,
    gravity: c_ushort,
    smart_jump: c_int,
    zvuky: [[u8; 16]; 17],
    start_stage: u8,
    freez_time: u8,
    unfreez_sound: u8,
    god_time: u8,
    ungod_sound: u8,
    start_action: u8,
}

// ---- State 41 hi-score-table state ------------------------------------
static mut hs_started: u8 = 0;
static mut hs_done: u8 = 0;

// ---- TX translation table ------------------------------------------------
// TX(ja, n) == g_tx[(ja)-1][(n)-1]  (siriel.h).  Returns the translated cell
// up to its NUL terminator.  n is the 1-based TX index (e.g. TX(g_ja,12)).
// g_tx is a static, so the borrow is 'static.
fn tx_str(n1: usize) -> &'static [u8] {
    unsafe {
        let ja = g_ja as usize; /* 1 = English, 2 = Slovak */
        let row = &g_tx[ja - 1];
        let cell = &row[n1 - 1];
        let mut end = 0;
        while end < cell.len() && cell[end] != 0 {
            end += 1;
        }
        &cell[..end]
    }
}

// ---------------------------------------------------------------------------
// State 41: high-score table (GAME.INC show_hi_score_init / _step)
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn show_hi_score_init() {
    hs_done = 0;

    /* The box border + interior fill come from the GLIST menu frame, the
     * SAME decoration mechanism the level selector / quit box use. */
    cc_draw_menu_frame(180, 140, 14, 10);

    /* 'Hi-scores' centred at y=145, colour 15.  fb_vstr_nobg draws ONLY the
     * lit glyph pixels (no bg fill) so the GLIST frame interior shows
     * through the letters. */
    {
        let title = tx_str(12);
        let tw = title.len() as c_int;
        let cx = (FBW / 2) - (tw * CHARDX / 2);
        fb_vstr_nobg(cx, 145, title.as_ptr() as *const c_char, 15);
    }

    /* for f:=1 to 10 do begin
     *   name  = "%d. %s"        (rank + name)
     *     shadow:  fb_vstr_nobg(202, 145 + f*16, name, 0)
     *     main:    fb_vstr_nobg(200, 143 + f*16, name, 65 + f)
     *   score = "%d"
     *     shadow:  fb_vstr_nobg(352, 145 + f*16, score, 0)
     *     main:    fb_vstr_nobg(350, 143 + f*16, score, 65 + f)
     * end;
     * The shadow (offset +1/-2, colour 0) + main (colour 65+f) pair
     * reproduces the C printx(x+pox,y+poy,...,shadow=0) +
     * printx(x,y,...,textcolor=65+f) pair. */
    {
        // Read the whole table into a local (avoids touching the static).
        let hr: [t_hraci; 11] = ptr::addr_of!(g_hraci).read();
        for f in 1..=10 {
            let fci = f as c_int;
            let name = format!(
                "{}. {}",
                f,
                CStr::from_ptr(hr[f].buf.as_ptr() as *const c_char).to_string_lossy()
            );
            let score = format!("{}", hr[f].score);
            let y_shadow = 145 + fci * 16;
            let y_main = 143 + fci * 16;
            let col_main = (65 + fci) as u8;
            fb_vstr_nobg(202, y_shadow, name.as_ptr() as *const c_char, 0);
            fb_vstr_nobg(200, y_main, name.as_ptr() as *const c_char, col_main);
            fb_vstr_nobg(352, y_shadow, score.as_ptr() as *const c_char, 0);
            fb_vstr_nobg(350, y_main, score.as_ptr() as *const c_char, col_main);
        }
    }

    /* reload_sound(3,...,snd_acces); pust(3); */
    {
        let cfg = ptr::addr_of!(g_cfg).read();
        let zvukovy_subor = CStr::from_ptr(cfg.zvukovy_subor.as_ptr() as *const c_char);
        let snd_acces = CStr::from_ptr(cfg.snd_acces.as_ptr() as *const c_char);
        reload_sound(3, zvukovy_subor.as_ptr(), snd_acces.as_ptr());
        pust(3);
    }

    /* The init sets its own started flag (mirrors SI35.PAS). */
    hs_started = 1;
    fb_expand();
}

#[no_mangle]
pub unsafe extern "C" fn show_hi_score_step() {
    let k = engine_last_key();
    if hs_done != 0 {
        return;
    }
    if k != 0 {
        // clear_key_buffer_local(): the C host drains the key buffer itself,
        // so there is nothing left to drain here (no-op).
        if (k & 0x8000) == 0 {
            if k == KB_ENTER || k == KB_ESC || k == KB_SPACE {
                hs_done = 1;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Accessors used by engine.c's engine_step() state machine (state 41).
// These match the names declared in siriel.h so engine.c links with no edits.
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn show_hi_score_done() -> u8 {
    hs_done
}

#[no_mangle]
pub unsafe extern "C" fn hi_score_init_done() -> u8 {
    hs_started
}

#[no_mangle]
pub unsafe extern "C" fn hi_score_reset() {
    hs_started = 0;
    hs_done = 0;
}
