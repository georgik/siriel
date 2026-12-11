//! game_menu_info — port of `siriel-c/src/c/game_menu_info.c`: the Info / Help
//! sub-menu (GAME.INC `info_init` / `info_step`) + its scrolling help, engine
//! state 40.
//!
//! The Info / Help page draws a controls list + credits block on the top
//! frame and a scrolling help text on the bottom frame.  Dismissed on
//! Enter/Space/ESC; `info_ret` selects the state to return to
//! (10 = main menu, 21 = gameplay).
//!
//! FAITHFULNESS CONTRACT
//!   * Draw the HELP title + controls (tx[ja,3..6]) + credits block, load the
//!     'SCROLL' help block from the level DAT, decode it (bytes >15 only),
//!     build the 32-space-wrap-around buffer, and scroll a 30-char window one
//!     frame per engine_step.  Dismiss on Enter/Space/ESC.  The C
//!     `game_menu_info.c` is the reference; the Rust port must produce the
//!     same bytes / frames.
//!
//! ARCHITECTURE
//!   * Split out from `game_menu.c` so it can be ported to Rust as its own
//!     module one file at a time, without disturbing the other sub-menus that
//!     stay in `game_menu.c`.  The static no-op helpers
//!     (`clear_key_buffer_local` / `restore_font_local`) and the help-screen
//!     primitives (`linew` / `linew2` / `draw_frame`) are re-declared here as
//!     file-local copies: `game_menu.c` keeps its own copies (still used by
//!     the other sub-menus), this file keeps its own.  Internal linkage per
//!     TU => no symbol clash.
//!   * The build is MODULE-level: `rust=[...,"game_menu_info"]` drops the
//!     ENTIRE `game_menu_info.c` from the ref lib, so ALL its exports must be
//!     provided by Rust. `game_menu.c` still compiles the OTHER sub-menus.
//!   * The whole module is gated by `#![cfg(rust_game_menu_info)]`: when the
//!     module is still C, this file is inert and the C symbols win.

#![cfg(rust_game_menu_info)]
#![allow(dead_code)]
#![allow(unused)]

use core::ffi::{c_char, c_int, c_ushort};
use core::ptr;

// no_std seam: alloc-backed helpers.
#[cfg(feature = "no_std")]
use alloc::{vec, vec::Vec};

// ---- shared symbols -----------------------------------------------------
// Declared `extern "C"` so this links whether load235 is Rust or C, and
// regardless of which of these modules is currently ported.
extern "C" {
    // load235: the level DAT pointer the 'SCROLL' block is read from.
    pub static mut g_level_dat: *const c_char;

    // load235 single-block reader.
    pub fn load_level_block(
        dat: *const c_char,
        sub: *const c_char,
        buf: *mut u8,
        bufsz: c_int,
    ) -> c_int;

    // engine globals the Info page reads.
    pub static mut g_ja: u8;
    #[allow(private_interfaces)]
    pub static mut g_cfg: t_config;
    // TX(ja,n) = g_tx[(ja)-1][(n)-1]  (siriel.h)
    pub static mut g_tx: [u8; TX_N];

    // fb_draw.
    pub fn fb_vfill(c: c_int);
    pub fn fb_vstr(x: c_int, y: c_int, s: *const c_char, fg: c_int, bg: c_int);
    pub fn fb_vrect(x1: c_int, y1: c_int, x2: c_int, y2: c_int, c: c_int);
    pub fn fb_vchar(x: c_int, y: c_int, ch: u8, fg: c_int, bg: c_int);
    pub fn fb_expand();

    // engine_last_key(): the pending DOS key word this tick (engine.c).
    pub fn engine_last_key() -> c_ushort;

    // sound (sound module, ported to Rust).
    pub fn reload_sound(num: c_int, datfile: *const c_char, meno_hlavy: *const c_char);
    pub fn pust(snd: c_int);
}

// ---- TX macro (siriel.h: #define TX(ja,n) g_tx[(ja)-1][(n)-1]) ----------
// g_tx is a flat [2][27][21] byte array; element (ja,n) is a 21-byte C
// string starting at flat index ((ja-1)*27 + (n-1))*21.
const TX_N: usize = 2 * 27 * 21;

// ---- shared constants ---------------------------------------------------
const CHARDX: c_int = 8;
const CHARDY: c_int = 16;
const FBW: c_int = 640;
const FBH: c_int = 480;

// help-screen rule / marker colours.
const MENU_SCROLL_BG: c_int = 20;
const MENU_BORDER: c_int = 15;

// DOS key words (JXVAR.PAS) used by the dismiss test.  0x3920 is the Space
// key word (scan 0x39 + code 0x20).
const KB_ESC: c_ushort = 0x011b;
const KB_ENTER: c_ushort = 0x1c0d;

// scrolling-help buffer length (GAME.INC scroll_plocha[0..maxlen]).
const SCROLL_MAX: usize = 4096;

// ---- t_config -- the config record (siriel.h).  Only zvukovy_subor and
//      snd_acces are read here, but the layout must match so the field
//      offsets are correct.
#[repr(C)]
#[derive(Copy, Clone)]
struct t_config {
    zvuk: i32,
    cfg_present: i32,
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
    fli_abile: i32,
    ja_set: i32,
    scroll_sub: [u8; 16],
    vec_opt: [u8; 16],
    text_opt: [u8; 16],
    floor_opt: [u8; 16],
    test: i32,
    mapx: [u8; 16],
    firstmap: [u8; 16],
    crc_checking: i32,
    inicializacna_pauza: u16,
    snd_fireball: [u8; 12],
    snd_fir: [u8; 12],
    use_joystick: i32,
    font: [u8; 16],
    snd_change: [u8; 12],
    scan_x1: u8,
    scan_x2: u8,
    scan_y1: u8,
    scan_y2: u8,
    gravity: u16,
    smart_jump: i32,
    zvuky: [[u8; 16]; 17],
    start_stage: u8,
    freez_time: u8,
    unfreez_sound: u8,
    god_time: u8,
    ungod_sound: u8,
    start_action: u8,
}

// ---- State 40 info state ----------------------------------------------
static mut info_started: u8 = 0;
static mut info_done: u8 = 0;
static mut info_ret: c_int = 0;

// ---- scrolling-help text state ------------------------------------------
static mut scroll_plocha: [u8; SCROLL_MAX + 1] = [0u8; SCROLL_MAX + 1];
static mut scroll_counter: c_int = 0;
static mut scroll_inter: c_int = 0;
static mut scroll_smer: c_int = 0;
static mut scroll_size: c_int = 0;
static mut scroll_posuv: u8 = 0;
static mut scroll_poloha: u8 = 0;
static mut scroll_started: u8 = 0;
static mut scroll_done: u8 = 0;
static mut scroll_oldfont: [u8; 16] = [0u8; 16];

// clear_key_buffer_local / restore_font_local: no-ops.  The C host drains the
// key buffer itself (engine.c), and set_font() is a no-op in this build.
unsafe fn clear_key_buffer_local() {}
unsafe fn restore_font_local() {}

// c_strlen(s): length of a NUL-terminated byte slice.
fn c_strlen(s: &[u8]) -> usize {
    let mut i = 0;
    while i < s.len() && s[i] != 0 {
        i += 1;
    }
    i
}

// TX(ja,n): pointer to the (ja,n)-th 1-based language string (siriel.h).
unsafe fn tx(ja: u8, n: usize) -> *const c_char {
    let base = ptr::addr_of!(g_tx) as *const u8;
    let idx = ((ja as usize - 1) * 27 + (n - 1)) * 21;
    base.add(idx) as *const c_char
}

// ---------------------------------------------------------------------------
// help-screen primitives (GAME.INC) -- file-local copies.
// ---------------------------------------------------------------------------

// draw a hollow box border at (x,y) size w x h -- stand-in for old_frame.draw.
unsafe fn draw_frame(x: c_int, y: c_int, w: c_int, h: c_int) {
    fb_vrect(x, y, x + w, y, MENU_BORDER); /* top    */
    fb_vrect(x, y + h, x + w, y + h, MENU_BORDER); /* bottom */
    fb_vrect(x, y, x, y + h, MENU_BORDER); /* left   */
    fb_vrect(x + w, y, x + w, y + h, MENU_BORDER); /* right */
}

// linew(): a rule across the screen at y=199 and y=212.
unsafe fn linew() {
    fb_vrect(31, 199, 31 + 33 * CHARDX, 200, 1);
    fb_vrect(31, 212, 31 + 33 * CHARDX, 213, 1);
}

// linew2(): a marker char at (31, 200+posuv) -- used by scroll_text.
unsafe fn linew2(posuv: &mut u8, poloha: &mut u8) {
    let ch = (*poloha as u8) + b'0'; /* chr(poloha) */
    fb_vchar(31, 200 + (*posuv as c_int), ch, 15, 0);
}

// ---------------------------------------------------------------------------
// scroll_text_init / scroll_text_step  (GAME.INC)
// ---------------------------------------------------------------------------

// Loads the SCROLL help block (from the level DAT 'SCROLL' sub-block),
// decodes it (bytes >15 only), builds the wrap-around buffer, and scrolls a
// 30-char window.  Dismissed on Enter/Space/ESC.
unsafe fn scroll_text_init() {
    // buf[SCROLL_MAX + 1] -- load_level_block fills it (dekoduj(+2)).
    let mut buf: Vec<u8> = vec![0u8; SCROLL_MAX + 1];

    scroll_started = 1;
    scroll_done = 0;

    // strncpy(scroll_oldfont, "def_font2", 15)
    let font_src: &[u8] = b"def_font2\0";
    let n = c_strlen(font_src).min(15);
    scroll_oldfont[..n].copy_from_slice(&font_src[..n]);

    scroll_posuv = 0;
    scroll_smer = 1;
    scroll_poloha = 1;
    scroll_counter = 0;
    scroll_inter = 0;
    for f in 0..=SCROLL_MAX {
        scroll_plocha[f] = 0;
    }

    linew();

    // load_level_block does the exact original sequence (dekoduj(+2) applied
    // ONCE).  We build scroll_plocha from the already-decoded text (bytes
    // >15 only) -- no second +2 pass.
    let mut n = load_level_block(
        ptr::addr_of!(g_level_dat).read(),
        b"SCROLL\0".as_ptr() as *const c_char,
        buf.as_mut_ptr(),
        buf.len() as c_int,
    );

    if n > 0 {
        n = 0;
        let mut f = 0usize;
        while buf[f] != 0 && f < SCROLL_MAX {
            if buf[f] > 15 {
                scroll_plocha[n as usize] = buf[f];
                n += 1;
            }
            f += 1;
        }
        scroll_plocha[n as usize] = 0;
        scroll_size = n as c_int;
    } else {
        // no block -> tx[ja,14] = "No message"
        let p = tx(ptr::addr_of!(g_ja).read(), 14);
        let mut f = 0usize;
        while !p.is_null() && *p.add(f) as u8 != 0 && f < SCROLL_MAX {
            scroll_plocha[f] = *p.add(f) as u8;
            f += 1;
        }
        scroll_size = c_strlen(unsafe {
            core::slice::from_raw_parts(scroll_plocha.as_ptr(), SCROLL_MAX + 1)
        }) as c_int;
        // scroll_plocha[scroll_size] = 0  (set below)
    }

    // duplicate the text with a 32-space gap before/after for smooth
    // scrolling (GAME.INC: the scroll_size<maxlen-60 branch).
    if scroll_size < SCROLL_MAX as c_int - 60 {
        let mut f: c_int = scroll_size;
        while f >= 0 {
            scroll_plocha[(f as usize) + 32] = scroll_plocha[f as usize];
            f -= 1;
        }
        scroll_size += 33;
        for f in 0..32 {
            scroll_plocha[f as usize] = b' ';
            scroll_plocha[(f as usize) + scroll_size as usize] = b' ';
        }
        scroll_size += 32;
    }

    // NUL-terminate the (possibly "No message") buffer.
    if scroll_size >= 0 {
        scroll_plocha[scroll_size as usize] = 0;
    }
}

// Returns 1 (scroll_text_step) when the help text was dismissed.
unsafe fn scroll_text_step() -> bool {
    if scroll_done != 0 {
        return false;
    }
    // inc(scroll_inter) each tick; advance the text window every 4 ticks
    scroll_inter += 1;
    if scroll_inter == 4 {
        scroll_inter = 0;
        scroll_counter += 1;
    }
    if scroll_counter > scroll_size - 30 {
        scroll_counter = 0;
    }

    // pch[48] -- the 30-char window.
    let mut pch: [u8; 48] = [0u8; 48];
    let mut f = 1usize;
    while f <= 30 && (scroll_counter as usize + f) < scroll_size as usize {
        let c = scroll_plocha[scroll_counter as usize + f];
        let pl = c_strlen(&pch);
        if pl < 47 {
            pch[pl] = c;
        }
        f += 1;
    }
    // NUL-terminate pch.
    pch[c_strlen(&pch)] = 0;

    scroll_posuv += scroll_smer as u8;
    if scroll_posuv == 10 || scroll_posuv == 0 {
        scroll_smer = -scroll_smer;
        scroll_poloha += 1;
        if scroll_poloha == 7 {
            scroll_poloha = 1;
        }
    }

    // render the 30-char window on the info bottom frame (stand-in for
    // printx2 at 40-scroll_inter*2, 200+scroll_posuv)
    let pch_ptr: *const c_char = pch.as_ptr() as *const c_char;
    fb_vstr(40, 300, pch_ptr, 15, MENU_SCROLL_BG);
    linew2(&mut scroll_posuv, &mut scroll_poloha);

    let k = engine_last_key();
    if k != 0 {
        clear_key_buffer_local();
        if (k == KB_ENTER) || (k == 0x3920) || (k == KB_ESC) {
            scroll_done = 1;
            restore_font_local();
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// State 40: Info / Help  (GAME.INC info_init / info_step)
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn info_init() {
    info_done = 0;

    // clear the area we own (draw_scr stand-in).
    fb_vfill(0);

    // old_frame.draw frames: top (controls) and bottom (scrolling help).
    draw_frame(125, 2, 336, 96);
    draw_frame(125, 150, 336, 96);

    // ' HELP:' title  -- tx[ja,15]
    let title = tx(ptr::addr_of!(g_ja).read(), 15);
    fb_vstr(0, 10, title, 14, 0);

    // controls -- tx[ja,3..6]
    let c1 = tx(ptr::addr_of!(g_ja).read(), 3);
    let c2 = tx(ptr::addr_of!(g_ja).read(), 4);
    let c3 = tx(ptr::addr_of!(g_ja).read(), 5);
    let c4 = tx(ptr::addr_of!(g_ja).read(), 6);
    fb_vstr(0, 30, c1, 15, 0);
    fb_vstr(0, 50, c2, 15, 0);
    fb_vstr(0, 70, c3, 15, 0);
    fb_vstr(0, 90, c4, 15, 0);

    // Info: credits block (hard-coded strings, matching the C reference).
    fb_vstr(0, 160, b"Info:\0".as_ptr() as *const c_char, 14, 0);
    fb_vstr(0, 180, b"Juraj Michlek\0".as_ptr() as *const c_char, 14, 0);
    fb_vstr(
        0,
        200,
        b"e-mail: georgi@post.sk\0".as_ptr() as *const c_char,
        9,
        0,
    );
    fb_vstr(
        0,
        220,
        b"http://www.geocities.com/Area51/Stargate/3929\0".as_ptr() as *const c_char,
        11,
        0,
    );
    fb_vstr(
        0,
        235,
        b"Greetings: Oozy, RAMbo, TRAMP, Misu, Expa\0".as_ptr() as *const c_char,
        15,
        0,
    );
    fb_vstr(
        0,
        248,
        b"Paradion, Mumo, K\0".as_ptr() as *const c_char,
        15,
        0,
    );

    // reload_sound(3,...,snd_acces); pust(3); linew();
    let zvukovy_subor = ptr::addr_of!(g_cfg).read().zvukovy_subor;
    let snd_acces = ptr::addr_of!(g_cfg).read().snd_acces;
    reload_sound(
        3,
        zvukovy_subor.as_ptr() as *const c_char,
        snd_acces.as_ptr() as *const c_char,
    );
    pust(3);
    linew();

    // scroll_text_init
    scroll_text_init();

    // Mirrors SI35.PAS: `if not info_started then begin info_init;
    // info_started := true; end;` -- the init sets its own started flag so
    // the init-once guard (info_init_done()) works like the others.
    info_started = 1;
    fb_expand();
}

#[no_mangle]
pub unsafe extern "C" fn info_step() {
    // advance the scrolling help one frame per engine_step.  When the user
    // presses Enter/Space/ESC scroll_text_step sets scroll_done, which we
    // propagate to info_done.
    if scroll_text_step() {
        info_done = 1;
        restore_font_local();
    }
}

// ---------------------------------------------------------------------------
// Accessors used by engine.c's engine_step() state machine (state 40).
// These match the names declared in siriel.h so engine.c links with no edits.
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn info_finished() -> u8 {
    info_done
}

#[no_mangle]
pub unsafe extern "C" fn info_ret_get() -> c_int {
    info_ret
}

#[no_mangle]
pub unsafe extern "C" fn info_ret_set(v: c_int) {
    info_ret = v;
}

#[no_mangle]
pub unsafe extern "C" fn info_init_done() -> u8 {
    info_started
}

#[no_mangle]
pub unsafe extern "C" fn info_reset() {
    info_started = 0;
    info_done = 0;
    scroll_done = 0;
}
