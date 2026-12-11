//! game_menu_inventory — port of `siriel-c/src/c/game_menu_inventory.c`:
//! the **inventory / pause overlay** + the item-activation **[TEXT] dialog**.
//!
//!   State 21/23  menu_init / menu_step                     (the overlay)
//!   State 23     pouzi_predmet_init / pouzi_predmet_step  ([TEXT] dialog)
//!
//! menu_init() paints the inventory overlay once (a boxed jxmenu list of the
//! carried objects + a Return option); menu_step() reads one key per
//! engine_step (navigate the cursor up/down with wrap-around, jump on a
//! hotkey, commit on Enter / Space / ESC) and, on a committed item used from
//! its activation zone, queues the step-able pouzi_predmet [TEXT] dialog.
//! pouzi_predmet_step() advances exactly one command/text token per
//! engine_step — a 74-entry command table (SOUND / PIC / GOMAP / HIEVENT /
//! PULZX / …) or a plain text line.
//!
//! This is the SPLIT-OUT of the inventory overlay from `game_menu.c` (the
//! **seventh + eighth** of the 8 game_menu sub-menus — the last two) so it can
//! be ported to Rust as its own module (game_menu_inventory).
//!
//! FAITHFULNESS CONTRACT
//!   * `game_menu_inventory.c` is the reference.  menu_init / menu_step must
//!     paint + navigate the overlay exactly as the C does, and pouzi_predmet
//!     must step the [TEXT] dialog one token per engine_step identically, so
//!     engine.c state 21/23 observes the same pp_* / inv_* flags.
//!   * Text is rendered with the tiny 5x7 bitmap font (`fb_vstr_nobg`,
//!     mirroring print_normal); the old_frame box is `cc_draw_menu_frame`.
//!
//! ARCHITECTURE
//!   * The build is MODULE-level: `rust=[...,"game_menu_inventory"]` drops the
//!     ENTIRE game_menu_inventory.c from the ref lib, so ALL its exports must
//!     be provided by Rust. `game_menu.c` keeps its own static copies of the
//!     shared jxmenu primitives; this file keeps its own. Internal linkage
//!     per TU => no symbol clash.
//!   * The whole module is gated by `#![cfg(rust_game_menu_inventory)]`: when
//!     the module is still C, this file is inert and the C symbols win.

#![cfg(rust_game_menu_inventory)]
#![allow(dead_code)]
#![allow(unused)]
#![allow(non_upper_case_globals)]

use core::alloc::Layout;
// alloc_zeroed: std::alloc on desktop, alloc::alloc under no_std.
#[cfg(feature = "no_std")]
use alloc::alloc::alloc_zeroed;
use core::ffi::{c_char, c_int, c_long, c_ushort, CStr};
use core::ptr;
#[cfg(not(feature = "no_std"))]
use std::alloc::alloc_zeroed;

// no_std seam: alloc-backed helpers.
#[cfg(feature = "no_std")]
use alloc::string::ToString;

// ---- shared symbols ---------------------------------------------------
// Declared `extern "C"` so this links whether load235 is Rust or C, and
// regardless of which of these game_menu sub-menus is currently ported.
// The pp_* / inv_* / g_mov globals live in engine.c (still C); g_vec / g_cfg
// / st / g_miestnost / g_nahrane_veci are re-exported by load235 (Rust).
extern "C" {
    pub static mut g_ja: u8;

    // TX(ja,n) == g_tx[(ja)-1][(n)-1]  (siriel.h).
    pub static g_tx: [[[u8; 21]; 27]; 2];

    // The config record (siriel.h t_config).  The full layout is replicated
    // so the field offsets (start_action / zvukovy_subor / scan_x1..y2 /
    // font) are correct.
    #[allow(private_interfaces)]
    pub static mut g_cfg: t_config;

    // The object array, the current room, the carried-object count, the stage.
    pub static mut g_vec: [TPredmet; 201];
    pub static mut g_miestnost: c_ushort;
    pub static mut g_nahrane_veci: c_ushort;
    pub static mut g_mov: c_ushort;
    // st : the current level's room record (siriel.h t_stage).
    pub static mut st: TStage;

    // menu_x := 4 (MENU35.INC overlay flag).
    pub static mut menu_x: c_ushort;

    /* item-activation [TEXT] dialog flags (engine.c, shared). */
    pub static mut pp_started: u8;
    pub static mut pp_done: u8;
    pub static mut pp_pending: u8;
    pub static mut pp_num: c_ushort;
    pub static mut pp_z: c_ushort;
    pub static mut pp_return: u8;
    pub static mut pp_wait_mode: u8;
    pub static mut pp_wait_left: c_ushort;
    pub static mut pp_wait_cmd: u8;
    pub static mut pp_jump: u8;
    pub static mut pp_breaker: u8;
    pub static mut pp_close: u8;
    pub static mut pp_xx: c_ushort;
    pub static mut pp_count: c_ushort;
    pub static mut pp_s: [c_char; 128];

    /* inventory overlay flags (engine.c, shared). */
    pub static mut inv_init: u8;
    pub static mut inv_done: u8;
    pub static mut inv_direct_done: u8;
    pub static mut inv_result: u8;
    pub static mut inv_f: c_ushort;

    // fb_draw (fb_draw.h).
    pub fn fb_vstr_nobg(x: c_int, y: c_int, s: *const c_char, col: u8);
    pub fn fb_expand();

    // engine_last_key(): the pending DOS key word this tick (engine.c).
    pub fn engine_last_key() -> c_ushort;

    // engine.c render / inventory helpers.
    pub fn cc_clear_bitmap();
    pub fn cc_own(f: c_int) -> c_ushort;
    pub fn cc_set_own(f: c_int, v: u8);
    pub fn cc_reprint_predmet();
    pub fn cc_put_obj_sprite(x: c_uint, y: c_uint, obr: c_ushort, col: u8);
    pub fn cc_put_char_cell(x: c_uint, y: c_uint, cell: u8, col: u8);
    pub fn cc_zhasni_vec(v: *mut TPredmet);
    pub fn cc_draw_inventar();
    pub fn cc_get_si(x: *mut c_ushort, y: *mut c_ushort);
    pub fn cc_get_pxpy(px: *mut c_int, py: *mut c_int);
    pub fn cc_set_si(x: c_ushort, y: c_ushort);
    pub fn cc_gomap(a: u8);
    pub fn cc_zisti_vec();
    pub fn cc_use_vec(mov: c_ushort);
    pub fn cc_draw_menu_frame(x: c_int, y: c_int, dx: c_int, dy: c_int);

    // cc_pp_set_key: TEST HOOK (engine.c) — cc_pp_probe injects Enter.
    pub fn cc_pp_set_key(k: c_ushort);

    // load235 (load235.c) — [TEXT] / [VEC] readers + GEO.PAS extractors.
    pub fn vrat_text(n: c_ushort, dst: *mut c_char, sz: c_int);
    pub fn vatr_nazov_c(f: c_ushort) -> *const c_char;
    pub fn val(s: *const c_char, out: *mut c_long) -> c_int;
    pub fn mov_string(src: *const c_char, dst: *mut c_char, dstsz: c_int, poradie: *mut c_ushort);

    // map load/save (load235.c).
    pub fn load_map(n: u8);
    pub fn save_map(n: u8);

    // sound (sound module).
    pub fn pust(snd: c_int);
    pub fn reload_sound(num: c_int, datfile: *const c_char, meno_hlavy: *const c_char);
}

// Re-declare c_uint for the sprite/cell helpers (C `unsigned`).
use core::ffi::c_uint;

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
// Constants (mirror game_menu_inventory.c).
// ---------------------------------------------------------------------------
const FBW: c_int = 640;
const CHARDX: c_int = 8;
const CHARDY: c_int = 16;
const MENU_TITLE_FG: u8 = 15;

// DOS key words (JXVAR.PAS) used by the overlay navigation + commit.
// Up: 0x4800 ArrowUp / 0x4b00 Ctrl-K / 0x4838 / 0x4b34 / 0x4a2d.
// Down: 0x5000 ArrowDown / 0x4d00 Ctrl-M / 0x5032 / 0x4d36 / 0x4e2b.
const KB_UP1: c_ushort = 0x4800;
const KB_UP2: c_ushort = 0x4b00;
const KB_UP3: c_ushort = 0x4838;
const KB_UP4: c_ushort = 0x4b34;
const KB_UP5: c_ushort = 0x4a2d;
// Down alt set.
const KB_DOWN1: c_ushort = 0x5000;
const KB_DOWN2: c_ushort = 0x4d00;
const KB_DOWN3: c_ushort = 0x5032;
const KB_DOWN4: c_ushort = 0x4d36;
const KB_DOWN5: c_ushort = 0x4e2b;
// Space 0x3920, Enter 0x1c0d, ESC 0x011b.
const KB_SPACE: c_ushort = 0x3920;
const KB_ENTER: c_ushort = 0x1c0d;
const KB_ESC: c_ushort = 0x011b;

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

// t_stage -- the current level's map grid (st.mie is array[0..39][0..26]).
#[repr(C)]
#[derive(Copy, Clone)]
struct TStage {
    meno: [u8; 20],
    obr: [u8; 12],
    mie: [[u8; 27]; 40],
    stav: u8,
}

// t_config -- the config record (siriel.h).  Full layout so offsets match.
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

// ---- jxmenu_typ (JXMENU.PAS) + TPrint/opt + TFrame stand-ins. ----------
// dat[1..64] is 1-based, so the buffer must hold index 64 (dat[0] unused).
#[repr(C)]
#[derive(Copy, Clone)]
struct t_polozka_menu {
    meno: [u8; 64],
    x: c_ushort,
    y: c_ushort,
    k: c_ushort,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct t_jxmenu_typ {
    dat: [t_polozka_menu; 64],
    pocet: u8,
    first: u8,
    vybrane: u8,
    roll: u8,
    posuv: u8,
    x: c_ushort,
    y: c_ushort,
    x1: c_ushort,
    y1: c_ushort,
    col1: c_ushort,
    col2: c_ushort,
    col3: c_ushort,
    meno: [u8; 64],
    draw_menu: c_int,
}

// JXEFEKT.PAS TPrint (pp_napis3.opt^).
#[repr(C)]
#[derive(Copy, Clone)]
struct t_pp_option {
    px: c_int,
    py: c_int,
    text_color: u8,
    shadow_color: u8,
    roll_color: u8,
    shadow: u8,
    center: u8,
}

// JXEFEKT.PAS TFrame.
#[repr(C)]
#[derive(Copy, Clone)]
struct t_pp_frame {
    fill_color: u8,
    save: u8,
    killable: u8,
    version: u8,
    size_x: c_ushort,
    size_y: c_ushort,
    P1x: c_ushort,
    P1y: c_ushort,
    P2x: c_ushort,
    P2y: c_ushort,
}

// ---- file-local state (mirrors game_menu_inventory.c) -----------------
static mut m_palette_speed: u8 = 30;
static mut m_text_y: c_ushort = 150;
static mut m_text_x: c_ushort = 100;
static mut m_no_line: c_ushort = 32;
static mut m_automatic: u8 = 1;
/* 'center' -- MENU35.INC's Pascal `center`, left at its default FALSE: it is
never assigned anywhere in the Pascal dialog code.  FALSE selects the
non-center branch of the text handler, which advances lajn per token so
multiline text is spaced on the Y axis. */
static mut m_center: u8 = 0;
static mut m_pic_x: c_ushort = 50;
static mut m_pic_y: c_ushort = 50;
static mut m_lajn: c_ushort = 0;
static mut m_tma: u8 = 0; /* 'dark' flag: C-C redraws every frame -> 0 */
static mut g_pp_dbg: c_int = 1; /* [PP] token trace (debug) */

/* the IFPOCKET/TAKEPOCKET/... comparison counters (SETVENT..HIEVENT). */
static mut g_dej: [c_long; 128] = [0; 128];

/* TPrint opt + the two TFrames. */
static mut m_pp_opt: t_pp_option = unsafe { core::mem::zeroed() };
static mut m_pp_new_frame: t_pp_frame = unsafe { core::mem::zeroed() };
static mut m_pp_pic_frame: t_pp_frame = unsafe { core::mem::zeroed() };

/* the overlay jxmenu table (new/disposed via calloc). */
static mut g_inv_menu: *mut t_jxmenu_typ = ptr::null_mut();

/* TEST HOOK: cc_pp_probe injects Enter at this 0-based step. */
static mut g_pp_key_step: c_int = -1;

/* the 74-entry command table (MENU35.INC pouzi_predmet prikazy).  Index 0 is
unused; indices 1..73 are the command keywords.  Uses `&str` so the table is
a valid const (byte-string slicing in a static is not const-stable). */
static PAZY: &[&str; 74] = &[
    "",
    "SOUND",
    "ANIM",
    "CLS",
    "SCROFF",
    "SCRON",
    "REDRAW",
    "ANIMONLY",
    "DRAWINTRO",
    "KEY",
    "SETDEF",
    "AUTODEF",
    "TEXT_Y",
    "NO_LINE",
    "TEXTCOL",
    "REINIT",
    "P",
    "TEXT_X",
    "CENTER",
    "STAGE",
    "SHOWSIR",
    "SHOWCHAT",
    "SETPIC",
    "NEWSCR",
    "PIC",
    "UNHIDE",
    "SCORE",
    "END",
    "GOTO",
    "SETNEW",
    "RESET",
    "SETOTNEW",
    "NEWTEX",
    "LOADMAP",
    "SAVEMAP",
    "SIRXY",
    "HIDE",
    "GOMAP",
    "IFPOCKET",
    "TAKEPOCKET",
    "GIVEPOCKET",
    "SETEVENT",
    "INCEVENT",
    "DECEVENT",
    "IFEVENT",
    "LOEVENT",
    "HIEVENT",
    "DONTUSE",
    "USE",
    "DRAWGIF",
    "THEEND",
    "LOSELIFE",
    "GAINLIFE",
    "FONT",
    "DEFFONT",
    "SETBACKGIF",
    "DRAWGIFNUM",
    "SCAN",
    "SETWAY",
    "SETLIFT",
    "SPEEDLIFT",
    "WAYLIFT",
    "SETANIM",
    "SETOBR",
    "PULZX",
    "FASTDRAW",
    "SETFREEZ",
    "SETGOD",
    "SHADOW",
    "SHADOWCOL",
    "FRAME",
    "FRAME2",
    "FRAMEPIC",
    "REINIT2",
];

// ---------------------------------------------------------------------------
// C-string helpers.
// ---------------------------------------------------------------------------

// cstrlen(s): length of a NUL-terminated byte string.
#[inline]
unsafe fn cstrlen(s: *const c_char) -> usize {
    let mut i = 0usize;
    while !s.is_null() && *s.add(i) != 0 {
        i += 1;
    }
    i
}

// c_strncpy(dst[N], src, N): C strncpy (copy min(len,N), NUL-pad to N).
unsafe fn c_strncpy(dst: *mut c_char, src: *const c_char, n: usize) {
    let s = CStr::from_ptr(src).to_bytes();
    let copy = n.min(s.len());
    for i in 0..copy {
        ptr::addr_of_mut!(*dst).add(i).write(s[i] as c_char);
    }
    for i in copy..n {
        ptr::addr_of_mut!(*dst).add(i).write(0 as c_char);
    }
}

// mov_command_c(src, dst, dstsz, poradie): extract one ';'-delimited token
// from src (advancing *poradie) into dst.  Faithful port of the C.
unsafe fn mov_command_c(
    src: *const c_char,
    dst: *mut c_char,
    dstsz: c_int,
    poradie: *mut c_ushort,
) {
    let s = CStr::from_ptr(src).to_bytes();
    let len = s.len();
    let mut p: usize = ptr::addr_of!(*poradie).read() as usize;
    let mut n: usize = 0;
    if p <= len {
        loop {
            if s[p - 1] != b';' {
                if n < (dstsz as usize) - 1 {
                    ptr::addr_of_mut!(*dst).add(n).write(s[p - 1] as c_char);
                }
                n += 1;
                p += 1;
            }
            if p > len {
                break;
            }
            if s[p - 1] == b';' {
                break;
            }
        }
        p += 1;
    }
    let idx = if n < dstsz as usize {
        n
    } else {
        (dstsz - 1) as usize
    };
    ptr::addr_of_mut!(*dst).add(idx).write(0 as c_char);
    ptr::addr_of_mut!(*poradie).write(p as c_ushort);
}

// mov_part_c(src, dst, dstsz, poradie): extract one '/'-delimited token.
unsafe fn mov_part_c(src: *const c_char, dst: *mut c_char, dstsz: c_int, poradie: *mut c_ushort) {
    let s = CStr::from_ptr(src).to_bytes();
    let len = s.len();
    let mut p: usize = ptr::addr_of!(*poradie).read() as usize;
    let mut n: usize = 0;
    if p <= len {
        loop {
            if s[p - 1] != b'/' {
                if n < (dstsz as usize) - 1 {
                    ptr::addr_of_mut!(*dst).add(n).write(s[p - 1] as c_char);
                }
                n += 1;
                p += 1;
            }
            if p > len {
                break;
            }
            if s[p - 1] == b'/' {
                break;
            }
        }
        p += 1;
    }
    let idx = if n < dstsz as usize {
        n
    } else {
        (dstsz - 1) as usize
    };
    ptr::addr_of_mut!(*dst).add(idx).write(0 as c_char);
    ptr::addr_of_mut!(*poradie).write(p as c_ushort);
}

// mov_part_num_c(src, out, poradie): next '/'-part parsed as a number.
unsafe fn mov_part_num_c(src: *const c_char, out: *mut c_ushort, poradie: *mut c_ushort) {
    let mut row = [0u8; 256];
    let mut lv: c_long = 0;
    mov_part_c(
        src,
        row.as_mut_ptr() as *mut c_char,
        row.len() as c_int,
        poradie,
    );
    val(row.as_ptr() as *const c_char, &mut lv);
    ptr::addr_of_mut!(*out).write(lv as c_ushort);
}

// is_command_c(src, dst, dstsz): true when the token is a <meta> (<...>) or
// #command; when true and the first char is not '#', the token is trimmed
// (drops the <…> / leading #).  Faithful port of the C aliasing.
unsafe fn is_command_c(src: *const c_char, dst: *mut c_char, dstsz: c_int) -> bool {
    let s = CStr::from_ptr(src).to_bytes();
    let len = s.len();
    let mut iscmd = false;
    if (len > 2 && s[0] == b'<' && s[len - 1] == b'>') || (len >= 1 && s[0] == b'#') {
        iscmd = true;
    }
    if iscmd && s[0] != b'#' {
        // <...> meta: drop BOTH the leading '<' and the trailing '>'.
        let mut i = 1usize;
        let mut n = 0usize;
        while i + 1 < len && n < (dstsz as usize) - 1 {
            ptr::addr_of_mut!(*dst).add(n).write(s[i] as c_char);
            n += 1;
            i += 1;
        }
        ptr::addr_of_mut!(*dst).add(n).write(0 as c_char);
    } else if iscmd && s[0] == b'#' {
        // # meta: drop only the leading '#'.
        let mut i = 1usize;
        let mut n = 0usize;
        while i < len && n < (dstsz as usize) - 1 {
            ptr::addr_of_mut!(*dst).add(n).write(s[i] as c_char);
            n += 1;
            i += 1;
        }
        ptr::addr_of_mut!(*dst).add(n).write(0 as c_char);
    } else {
        c_strncpy(dst, src, (dstsz as usize) - 1);
        ptr::addr_of_mut!(*dst)
            .add(dstsz as usize)
            .write(0 as c_char);
    }
    iscmd
}

// ---------------------------------------------------------------------------
// Engine side-effect stubs (sound / palette / map transfer) -- no-ops,
// mirroring the C statics exactly (they do not affect the framebuffer).
// ---------------------------------------------------------------------------
unsafe fn increase_palette_local(_black: u32, _palx: u32, _speed: u32) {}
unsafe fn decrease_palette_local(_palx: u32, _speed: u32) {}
unsafe fn redraw_local(_b: u8) {}
unsafe fn redraw3_local() {}
// clear_bitmap_local(): mirror the C static -> cc_clear_bitmap().
unsafe fn clear_bitmap_local() {
    cc_clear_bitmap();
}
// clear_key_buffer_local(): no-op, mirroring the C static (see game_menu.c).
unsafe fn clear_key_buffer_local() {}
unsafe fn set_def_local() {}
unsafe fn set_font_local2(_s: *const c_char) {}
unsafe fn play_ani_local(_s: *const c_char) {}
unsafe fn rewait_local() {}
unsafe fn write_error_local(_s: *const c_char) {}
unsafe fn strata_zivota_local() {}
unsafe fn odomkni_dvere(_a: u32, _b: u32) {}
unsafe fn uloz_nazov_obrazku(_a: u32, _z: *const c_char, _b: u32, _c: u32) {}
unsafe fn stage_image_local(_b: u32) {}
unsafe fn go_to_new_stage_local(_a: u32, _b: u32, _c: u32) {}
unsafe fn write_palette_local(_black: u32, _count: u32) {}
unsafe fn draw_it_local(_z: *const c_char, _b: u32, _c: u32) {}
unsafe fn accomplished_local() {}
unsafe fn set_si_local(_a: u32, _b: u32, _c: u32, _d: u32, _e: u32) {}
unsafe fn set_coords_local(_a: u32, _b: u32, _c: u32) {}
unsafe fn set_ar_local(_a: *mut u8) {}

unsafe fn new_screen_local() {
    decrease_palette_local(255, m_palette_speed as u32);
    redraw_local(1);
    increase_palette_local(0, 255, m_palette_speed as u32);
}
unsafe fn cls_local() {
    decrease_palette_local(255, m_palette_speed as u32);
    clear_bitmap_local();
    m_lajn = 0;
}

// ---------------------------------------------------------------------------
// TPrint methods (pp_napis3).
// ---------------------------------------------------------------------------
unsafe fn pp_napis3_init(px: c_int, py: c_int, tcol: u8, cs: u8, roll: u8, pc: u8, ps: u8) {
    m_pp_opt.px = px;
    m_pp_opt.py = py;
    m_pp_opt.text_color = tcol;
    m_pp_opt.shadow_color = cs;
    m_pp_opt.roll_color = roll;
    m_pp_opt.center = pc;
    m_pp_opt.shadow = ps;
}
unsafe fn pp_napis3_done() {}
unsafe fn pp_napis3_set_color(c: u8) {
    m_pp_opt.text_color = c;
}
unsafe fn pp_napis3_set_center(b: u8) {
    m_pp_opt.center = b;
}
unsafe fn pp_napis3_set_shadow(b: u8) {
    m_pp_opt.shadow = b;
}
unsafe fn pp_napis3_set_shadow_color(c: u8) {
    m_pp_opt.shadow_color = c;
}
unsafe fn pp_napis3_print(mut x: c_ushort, y: c_ushort, s: *const c_char) {
    let slen = cstrlen(s);
    if m_pp_opt.center != 0 {
        x = ((FBW / 2) - (slen as c_int * CHARDX / 2)) as c_ushort;
    }
    if m_pp_opt.shadow != 0 {
        fb_vstr_nobg(
            (x as c_int) + m_pp_opt.px,
            (y as c_int) + m_pp_opt.py,
            s,
            m_pp_opt.shadow_color,
        );
    }
    fb_vstr_nobg(
        (x as c_int) + m_pp_opt.px,
        (y as c_int) + m_pp_opt.py,
        s,
        m_pp_opt.text_color,
    );
}
unsafe fn pp_napis3_print_shad(x: c_ushort, y: c_ushort, s: *const c_char, b: u8) {
    let old = m_pp_opt.shadow;
    m_pp_opt.shadow = b;
    pp_napis3_print(x, y, s);
    m_pp_opt.shadow = old;
}

// ---------------------------------------------------------------------------
// TFrame methods (pp_new_frame / pp_pic_frame).  draw(x,y,dx,dy) ==
// old_frame.draw == cc_draw_menu_frame(x,y,dx,dy).
// ---------------------------------------------------------------------------
unsafe fn pp_new_init(_used: u8) {
    m_pp_new_frame.fill_color = 13;
    m_pp_new_frame.size_x = 16;
    m_pp_new_frame.size_y = 16;
    m_pp_new_frame.version = 0;
    m_pp_new_frame.save = 1;
    m_pp_new_frame.killable = 1;
}
unsafe fn pp_pic_init(_used: u8) {
    m_pp_pic_frame.fill_color = 13;
    m_pp_pic_frame.size_x = 16;
    m_pp_pic_frame.size_y = 16;
    m_pp_pic_frame.version = 0;
    m_pp_pic_frame.save = 1;
    m_pp_pic_frame.killable = 1;
}
unsafe fn pp_new_set_params() {
    m_pp_new_frame.fill_color = 13;
    m_pp_new_frame.size_x = 16;
    m_pp_new_frame.size_y = 16;
}
unsafe fn pp_pic_set_params() {
    m_pp_pic_frame.fill_color = 13;
    m_pp_pic_frame.size_x = 16;
    m_pp_pic_frame.size_y = 16;
}
unsafe fn pp_new_draw(x: c_ushort, y: c_ushort, dx: c_ushort, dy: c_ushort) {
    m_pp_new_frame.P1x = x;
    m_pp_new_frame.P1y = y;
    m_pp_new_frame.P2x = dx + 2;
    m_pp_new_frame.P2y = dy + 2;
    cc_draw_menu_frame(x as c_int, y as c_int, dx as c_int, dy as c_int);
}
unsafe fn pp_pic_draw(x: c_ushort, y: c_ushort, dx: c_ushort, dy: c_ushort) {
    m_pp_pic_frame.P1x = x;
    m_pp_pic_frame.P1y = y;
    m_pp_pic_frame.P2x = dx + 2;
    m_pp_pic_frame.P2y = dy + 2;
    cc_draw_menu_frame(x as c_int, y as c_int, dx as c_int, dy as c_int);
}
unsafe fn pp_new_get_back() {}
unsafe fn pp_new_put_back() {}
unsafe fn pp_new_kill_back() {}
unsafe fn pp_new_done() {}
unsafe fn pp_pic_get_back() {}
unsafe fn pp_pic_put_back() {}
unsafe fn pp_pic_kill_back() {}
unsafe fn pp_pic_done() {}

// ---------------------------------------------------------------------------
// jxmenu primitives used by the overlay (file-local static copies of the
// helpers game_menu.c keeps; internal linkage => no symbol clash).
// ---------------------------------------------------------------------------
unsafe fn draw_menu_item(m: *mut t_jxmenu_typ, f: c_int, hi: c_int) {
    let m = &*m;
    let d = &m.dat[f as usize];
    if hi != 0 {
        fb_vstr_nobg(
            d.x as c_int,
            d.y as c_int,
            d.meno.as_ptr() as *const c_char,
            m.col2 as u8,
        );
    } else {
        fb_vstr_nobg(
            d.x as c_int,
            d.y as c_int,
            d.meno.as_ptr() as *const c_char,
            m.col1 as u8,
        );
    }
}
unsafe fn vloz_jxmenu(
    x: c_ushort,
    y: c_ushort,
    meno: *const c_char,
    m: *mut t_jxmenu_typ,
    _k: c_ushort,
) {
    let m = &mut *m;
    let mut item: [u8; 80] = [0; 80];
    let mut n = 0usize;
    if m.pocet < 64 {
        m.pocet += 1;
        item[n] = b' ';
        n += 1;
        if !meno.is_null() {
            let mut p = meno;
            while !p.is_null() && n < 78 {
                let c = *p;
                if c == 0 {
                    break;
                }
                item[n] = c as u8;
                n += 1;
                p = p.add(1);
            }
        }
        item[n] = b' ';
        n += 1;
        item[n] = 0;
        let idx = m.pocet as usize;
        m.dat[idx].x = x;
        m.dat[idx].y = y;
        c_strncpy(
            m.dat[idx].meno.as_mut_ptr() as *mut c_char,
            item.as_ptr() as *const c_char,
            64,
        );
        m.dat[idx].k = _k;
    }
}
unsafe fn hi_jxmenu(f: c_ushort, m: *mut t_jxmenu_typ) {
    let me = &*m;
    if f >= 1 && f <= me.pocet as c_ushort {
        draw_menu_item(m, f as c_int, 1);
    }
}
unsafe fn normal_jxmenu(f: c_ushort, m: *mut t_jxmenu_typ) {
    let me = &*m;
    if f >= 1 && f <= me.pocet as c_ushort {
        draw_menu_item(m, f as c_int, 0);
    }
}
unsafe fn draw_jxmenu3(m: *mut t_jxmenu_typ) {
    paint_menu_items(m, 0);
}
unsafe fn paint_menu_items(m: *mut t_jxmenu_typ, hi: c_int) {
    let me = &*m;
    // title banner ' '+meno+' ' centred on the top edge.
    let mut title = [0u8; 80];
    let mut n = 0usize;
    title[n] = b' ';
    n += 1;
    let ml = cstrlen(me.meno.as_ptr() as *const c_char);
    title[1..1 + ml].copy_from_slice(&me.meno[..ml]);
    n = 1 + ml;
    title[n] = b' ';
    n += 1;
    title[n] = 0;
    let tw = cstrlen(title.as_ptr() as *const c_char);
    let tx = me.x as c_int + (me.x1 as c_int / 2) - (tw as c_int * CHARDX / 2);
    fb_vstr_nobg(
        tx,
        me.y as c_int + (CHARDY / 2),
        title.as_ptr() as *const c_char,
        MENU_TITLE_FG,
    );
    let pocet = me.pocet as c_int;
    for f in 1..=pocet {
        draw_menu_item(m, f, if f == hi { 1 } else { 0 });
    }
}
unsafe fn init_jxmenu(
    m: *mut t_jxmenu_typ,
    x: c_ushort,
    y: c_ushort,
    col1: c_ushort,
    col2: c_ushort,
    col3: c_ushort,
    meno: *const c_char,
) {
    ptr::addr_of_mut!(*m).write(unsafe { core::mem::zeroed() });
    ptr::addr_of_mut!((*m).x).write(x);
    ptr::addr_of_mut!((*m).y).write(y);
    ptr::addr_of_mut!((*m).col1).write(col1);
    ptr::addr_of_mut!((*m).col2).write(col2);
    ptr::addr_of_mut!((*m).col3).write(col3);
    ptr::addr_of_mut!((*m).roll).write(20);
    ptr::addr_of_mut!((*m).posuv).write(0);
    ptr::addr_of_mut!((*m).pocet).write(0);
    ptr::addr_of_mut!((*m).first).write(1);
    ptr::addr_of_mut!((*m).draw_menu).write(0);
    if !meno.is_null() {
        c_strncpy(ptr::addr_of_mut!((*m).meno).cast::<c_char>(), meno, 64);
    }
}
unsafe fn size_jxmenu(m: *mut t_jxmenu_typ, x: c_ushort, y: c_ushort) {
    ptr::addr_of_mut!((*m).x1).write(x);
    ptr::addr_of_mut!((*m).y1).write(y);
}
unsafe fn first_jxmenu(m: *mut t_jxmenu_typ, num: u8) {
    ptr::addr_of_mut!((*m).first).write(num);
}

// vrat_nazov(f): object-name lookup from the [VEC] name table.
unsafe fn vrat_nazov(cislo: c_ushort, dst: *mut c_char, sz: c_int) {
    if sz <= 0 {
        ptr::addr_of_mut!(*dst).write(0 as c_char);
        return;
    }
    let nm = vatr_nazov_c(cislo);
    c_strncpy(dst, nm, sz as usize - 1);
    ptr::addr_of_mut!(*dst)
        .add((sz - 1) as usize)
        .write(0 as c_char);
}

// ---------------------------------------------------------------------------
// pouzi_predmet_init -- item-activation / level-start [TEXT] dialog.
// ---------------------------------------------------------------------------
#[no_mangle]
pub unsafe extern "C" fn pouzi_predmet_init(mut num: c_ushort, typ: u8) -> u8 {
    let mut f: c_int = 0;
    let mut ff: c_int = 0;

    wr!(pp_done, 0);
    wr!(pp_started, 1);
    wr!(pp_wait_mode, 0);
    wr!(pp_jump, 0);
    wr!(pp_return, 1);
    wr!(pp_breaker, 0);
    wr!(pp_close, 0);
    m_lajn = 0;

    pp_napis3_init(2, 2, 15, 0, 0, 1, 0);
    pp_new_init(1);
    pp_new_set_params();
    pp_pic_init(1);
    pp_pic_set_params();

    /* typ: swap in the pointed-at object index. */
    if typ != 0 {
        let z = cc_own(num as c_int);
        wr!(pp_z, z);
        cc_set_own(num as c_int, 0);
        num = z;
    }

    /* funk side-effects for a direct object use. */
    if typ != 0 {
        let gv = unsafe { &mut *ptr::addr_of_mut!(g_vec) };
        let funk = gv[num as usize].funk;
        match funk {
            1 => {
                let nahn = rd!(g_nahrane_veci) as c_int;
                f = 1;
                while f <= nahn {
                    if gv[f as usize].mie == gv[num as usize].inf1 {
                        gv[f as usize].mie = rd!(g_miestnost);
                        cc_reprint_predmet();
                    }
                    f += 1;
                }
                new_screen_local();
            }
            2 => {
                let gv2 = unsafe { &mut *ptr::addr_of_mut!(g_vec) };
                let stg = unsafe { &mut *ptr::addr_of_mut!(st) };
                let fi = gv2[num as usize].inf1 as c_int;
                let f3 = gv2[num as usize].inf3 as c_int;
                let fi2 = gv2[num as usize].inf2 as c_int;
                let f4 = gv2[num as usize].inf4 as c_int;
                let v = gv2[num as usize].inf5;
                let mut ff2 = fi2;
                let mut ff1 = fi;
                while ff1 <= f3 {
                    ff2 = fi2;
                    while ff2 <= f4 {
                        stg.mie[ff1 as usize][ff2 as usize] = v as u8;
                        ff2 += 1;
                    }
                    ff1 += 1;
                }
            }
            4 => {
                let gv4 = unsafe { &mut *ptr::addr_of_mut!(g_vec) };
                let stg = unsafe { &mut *ptr::addr_of_mut!(st) };
                stg.mie[gv4[num as usize].inf1 as usize][gv4[num as usize].inf2 as usize] =
                    gv4[num as usize].inf3 as u8;
                odomkni_dvere(gv4[num as usize].inf1 as u32, gv4[num as usize].inf2 as u32);
            }
            _ => {}
        }
    }

    /* which text buffer to show. */
    let gv3 = unsafe { &mut *ptr::addr_of_mut!(g_vec) };
    let cfg = unsafe { &mut *ptr::addr_of_mut!(g_cfg) };
    let start_action = cfg.start_action;
    let inf7 = gv3[num as usize].inf7;
    if start_action != 0 || inf7 > 0 {
        clear_bitmap_local();
        if m_automatic != 0 {
            m_palette_speed = 30;
            m_text_y = 150;
            m_no_line = 32;
            m_automatic = 1;
            m_text_x = 100;
            m_pic_x = 50;
            m_pic_y = 50;
        }
        let xx: u8 = if start_action == 0 {
            inf7 as u8
        } else {
            start_action
        };
        cfg.start_action = 0;
        wr!(pp_count, 1);
        vrat_text(
            xx as c_ushort,
            ptr::addr_of_mut!(pp_s).cast::<c_char>(),
            128,
        );
    } else {
        wr!(pp_done, 1);
        pp_napis3_done();
        pp_new_done();
        pp_pic_done();
        rewait_local();
    }
    wr!(pp_num, num);

    if g_pp_dbg != 0 {
        eprintln!(
            "[PP-INIT] num={} start_action={} inf7={} -> pp_done={}",
            num,
            cfg.start_action,
            inf7,
            rd!(pp_done)
        );
    }
    1
}

// ---------------------------------------------------------------------------
// pouzi_predmet_step -- one command/text token per engine_step.
// ---------------------------------------------------------------------------
#[no_mangle]
pub unsafe extern "C" fn pouzi_predmet_step() {
    let mut k: c_ushort = 0;
    let mut sx: [c_char; 80] = [0; 80];
    let mut sc: [c_char; 80] = [0; 80];
    let mut zal: [c_char; 80] = [0; 80];

    if rd!(pp_done) != 0 {
        return;
    }

    /* waiting to close. */
    if rd!(pp_close) != 0 {
        k = engine_last_key();
        if k != 0 && (k & 0x8000) == 0 {
            clear_key_buffer_local();
            if k == KB_ENTER || k == KB_ESC || k == KB_SPACE {
                wr!(pp_close, 0);
                wr!(pp_done, 1);
                pp_napis3_done();
                pp_new_done();
                pp_pic_done();
                rewait_local();
            }
        }
        return;
    }

    /* waiting state: a KEY command (9/15/23/73) or a PULZX (64). */
    let wmode = rd!(pp_wait_mode);
    if wmode == 1 {
        k = engine_last_key();
        if k == 0 {
            return;
        }
        clear_key_buffer_local();
        wr!(pp_wait_mode, 0);
        let cmd = rd!(pp_wait_cmd);
        match cmd {
            15 => {
                pp_new_kill_back();
                pp_pic_kill_back();
                new_screen_local();
            }
            23 => cls_local(),
            73 => {
                pp_new_put_back();
                pp_pic_put_back();
            }
            _ => {}
        }
        return;
    } else if wmode == 2 {
        let left = rd!(pp_wait_left);
        wr!(pp_wait_left, left.wrapping_sub(1));
        if rd!(pp_wait_left) != 0 {
            return;
        }
        wr!(pp_wait_mode, 0);
        return;
    }

    let gv = unsafe { &mut *ptr::addr_of_mut!(g_vec) };
    let cfg = unsafe { &mut *ptr::addr_of_mut!(g_cfg) };
    let stg = unsafe { &mut *ptr::addr_of_mut!(st) };

    /* line exhausted (or a conditional jump requested): next buffer. */
    let pp_slen = cstrlen(ptr::addr_of!(pp_s).cast::<c_char>());
    let pcnt = rd!(pp_count);
    let pjump = rd!(pp_jump);
    let pxx = rd!(pp_xx);
    let pp_s_first = *ptr::addr_of!(pp_s).cast::<u8>();
    if pcnt >= pp_slen as c_ushort || pp_s_first == 0 || pjump > 0 {
        let mut xx = pxx;
        if pjump > 0 {
            xx += 1;
            wr!(pp_jump, 0);
        }
        xx += 1;
        vrat_text(xx, ptr::addr_of_mut!(pp_s).cast::<c_char>(), 128);
        wr!(pp_count, 1);
        let new_xx = rd!(pp_xx);
        let new_first = *ptr::addr_of!(pp_s).cast::<u8>();
        if new_xx > 255 || new_first == 0 {
            wr!(pp_close, 1);
            return;
        }
    }

    /* process exactly one token (command or text). */
    let mut por = 1u16;
    mov_command_c(
        ptr::addr_of!(pp_s).cast::<c_char>(),
        sx.as_mut_ptr(),
        sx.len() as c_int,
        &mut por,
    );

    let sx_is_cmd = is_command_c(
        sx.as_ptr() as *const c_char,
        sx.as_mut_ptr(),
        sx.len() as c_int,
    );

    if g_pp_dbg != 0 {
        let sb = unsafe { CStr::from_ptr(sx.as_ptr()).to_string_lossy().into_owned() };
        eprintln!(
            "[PP] tok='{}' cnt={} breaker={} done={} close={} lajn={} cx={} cy={}",
            sb,
            rd!(pp_count),
            rd!(pp_breaker),
            rd!(pp_done),
            rd!(pp_close),
            m_lajn,
            m_text_x,
            m_text_y as c_int + m_lajn as c_int * m_no_line as c_int
        );
    }

    if sx_is_cmd {
        let scb = unsafe { CStr::from_ptr(sx.as_ptr()).to_bytes().to_vec() };
        mov_part_c(
            sx.as_ptr() as *const c_char,
            sc.as_mut_ptr(),
            sc.len() as c_int,
            &mut por,
        );
        let mut found = false;
        let mut cis: usize = 1;
        while cis <= 73 {
            if PAZY[cis].as_bytes() == unsafe { CStr::from_ptr(sc.as_ptr()).to_bytes() } {
                found = true;
                mov_part_c(
                    sx.as_ptr() as *const c_char,
                    sc.as_mut_ptr(),
                    sc.len() as c_int,
                    &mut por,
                );
                match cis as c_int {
                    1 => {
                        reload_sound(
                            3,
                            cfg.zvukovy_subor.as_ptr() as *const c_char,
                            sc.as_ptr() as *const c_char,
                        );
                        pust(3);
                    }
                    2 => {
                        let mut ani = [0 as c_char; 160];
                        ani[0] = b'>' as c_char;
                        let sb = unsafe { CStr::from_ptr(sc.as_ptr()).to_bytes() };
                        let mut n = 1usize;
                        for &b in sb.iter() {
                            if n >= ani.len() - 1 {
                                break;
                            }
                            ani[n] = b as c_char;
                            n += 1;
                        }
                        ani[n] = 0;
                        play_ani_local(ani.as_ptr() as *const c_char);
                        write_palette_local(0, 256);
                        redraw_local(1);
                        increase_palette_local(0, 255, m_palette_speed as u32);
                        m_tma = 1;
                    }
                    3 => cls_local(),
                    4 => decrease_palette_local(255, m_palette_speed as u32),
                    5 => increase_palette_local(0, 255, m_palette_speed as u32),
                    6 => redraw_local(1),
                    7 => {
                        let mut ani = [0 as c_char; 160];
                        ani[0] = b'>' as c_char;
                        let sb = unsafe { CStr::from_ptr(sc.as_ptr()).to_bytes() };
                        let mut n = 1usize;
                        for &b in sb.iter() {
                            if n >= ani.len() - 1 {
                                break;
                            }
                            ani[n] = b as c_char;
                            n += 1;
                        }
                        ani[n] = 0;
                        play_ani_local(ani.as_ptr() as *const c_char);
                        write_palette_local(0, 256);
                        m_tma = 1;
                    }
                    8 => {}
                    9 => {
                        wr!(pp_wait_mode, 1);
                        wr!(pp_wait_cmd, 9);
                        return;
                    }
                    10 => set_def_local(),
                    11 => {
                        let mut v: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut v);
                        m_automatic = if v != 0 { 1 } else { 0 };
                    }
                    12 => {
                        let mut v: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut v);
                        m_text_y = v as c_ushort;
                    }
                    13 => {
                        let mut v: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut v);
                        m_no_line = v as c_ushort;
                    }
                    14 => {
                        let mut v: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut v);
                        pp_napis3_set_color(v as u8);
                    }
                    15 => {
                        increase_palette_local(0, 255, m_palette_speed as u32);
                        wr!(pp_wait_mode, 1);
                        wr!(pp_wait_cmd, 15);
                        return;
                    }
                    16 => {
                        m_lajn += 1;
                        if m_center == 0 {
                            m_text_x = 100;
                        }
                    }
                    17 => {
                        let mut v: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut v);
                        m_text_x = v as c_ushort;
                    }
                    18 => {
                        let mut v: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut v);
                        pp_napis3_set_center(v as u8);
                    }
                    19 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        let mut wb: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wb, &mut por);
                        go_to_new_stage_local(a as u32, wa as u32, wb as u32);
                    }
                    20 => {
                        cc_put_char_cell(m_pic_x as c_uint, m_pic_y as c_uint, 0, 13);
                    }
                    21 => {
                        cc_put_obj_sprite(
                            m_pic_x as c_uint,
                            m_pic_y as c_uint,
                            gv[rd!(pp_num) as usize].obr,
                            13,
                        );
                    }
                    22 => {
                        let mut v: c_long = 0;
                        let mut wp: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut v);
                        m_pic_x = v as c_ushort;
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wp, &mut por);
                        m_pic_y = wp;
                    }
                    23 => {
                        increase_palette_local(0, 255, m_palette_speed as u32);
                        wr!(pp_wait_mode, 1);
                        wr!(pp_wait_cmd, 23);
                        return;
                    }
                    24 => {
                        let mut v: c_long = 0;
                        let mut wa: c_ushort = 0;
                        let mut wb: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut v);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wb, &mut por);
                        if wa > 0 && wb > 0 {
                            cc_put_obj_sprite(wa as c_uint, wb as c_uint, v as c_ushort, 13);
                        } else {
                            let yy =
                                (m_text_y as c_int + m_lajn as c_int * m_no_line as c_int) as c_int;
                            cc_put_obj_sprite(m_text_x as c_uint, yy as c_uint, v as c_ushort, 13);
                        }
                    }
                    25 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_c(
                            sx.as_ptr() as *const c_char,
                            sc.as_mut_ptr(),
                            sc.len() as c_int,
                            &mut por,
                        );
                        let sc1 = *sc.as_ptr() as u8;
                        if a > 1 {
                            a += 126;
                        }
                        let nahn = rd!(g_nahrane_veci) as c_int;
                        let mut f = 1;
                        while f <= nahn {
                            if gv[f as usize].mie == sc1 as c_ushort {
                                gv[f as usize].mie = a as c_ushort;
                            }
                            f += 1;
                        }
                    }
                    26 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                    }
                    27 => wr!(pp_breaker, 1),
                    28 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        wr!(pp_xx, (a - 1) as c_ushort);
                    }
                    29 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        gv[rd!(pp_num) as usize].inf7 = a as c_ushort;
                    }
                    30 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        gv[rd!(pp_num) as usize].inf7 = a as c_ushort;
                        wr!(pp_xx, (a - 1) as c_ushort);
                    }
                    31 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_c(
                            sx.as_ptr() as *const c_char,
                            sc.as_mut_ptr(),
                            sc.len() as c_int,
                            &mut por,
                        );
                        let nahn = rd!(g_nahrane_veci) as c_int;
                        let mut f = 1;
                        while f <= nahn {
                            if gv[f as usize].c[4] == *sc.as_ptr() as u8 {
                                gv[f as usize].inf7 = a as c_ushort;
                            }
                            f += 1;
                        }
                    }
                    32 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        let mut wb: c_ushort = 0;
                        let mut wc: c_ushort = 0;
                        let mut wd: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wb, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wc, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wd, &mut por);
                        let f_lo = a as u16;
                        let f_hi = (wc as c_long + a) as u16;
                        let wb16 = wb as u16;
                        let wd16 = wd as u16;
                        let mut f = f_lo;
                        while f <= f_hi {
                            let mut ff = wb16;
                            while ff <= wb16.wrapping_add(wd16) {
                                stg.mie[f as usize][ff as usize] = wd16 as u8;
                                ff = ff.wrapping_add(1);
                            }
                            f = f.wrapping_add(1);
                        }
                    }
                    33 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        load_map(a as u8);
                        save_map(rd!(g_miestnost) as u8);
                    }
                    34 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        save_map(a as u8);
                    }
                    35 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        cc_set_si((a * 8 + 8) as c_ushort, (wa * 8 + 8) as c_ushort);
                    }
                    36 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_c(
                            sx.as_ptr() as *const c_char,
                            sc.as_mut_ptr(),
                            sc.len() as c_int,
                            &mut por,
                        );
                        let nahn = rd!(g_nahrane_veci) as c_int;
                        let mut f = 1;
                        while f <= nahn {
                            if gv[f as usize].c[4] == *sc.as_ptr() as u8 {
                                gv[f as usize].mie = a as c_ushort;
                                gv[f as usize].c[3] = a as u8;
                            }
                            f += 1;
                        }
                    }
                    37 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        cc_gomap(a as u8);
                    }
                    38 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        let mut f = 1;
                        while f <= 3 {
                            if cc_own(f as c_int) == gv[f as usize].cislo {
                                wr!(pp_xx, (wa - 1) as c_ushort);
                                wr!(pp_jump, 1);
                            }
                            f += 1;
                        }
                    }
                    39 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        let mut f = 1;
                        while f <= 3 {
                            let own = cc_own(f as c_int);
                            if own == gv[f as usize].cislo {
                                gv[f as usize].mie = wa as c_ushort;
                                cc_set_own(f as c_int, 0);
                                wr!(pp_jump, 1);
                            }
                            f += 1;
                        }
                    }
                    40 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        let mut sys = 0i32;
                        let mut f = 1;
                        while f <= 3 {
                            if cc_own(f as c_int) == 0 {
                                sys = 1;
                                let nahn = rd!(g_nahrane_veci) as c_int;
                                let mut ff = 1;
                                while ff <= nahn {
                                    if gv[ff as usize].cislo == a as c_ushort {
                                        gv[ff as usize].mie = 2;
                                        cc_set_own(f as c_int, ff as u8);
                                        break;
                                    }
                                    ff += 1;
                                }
                                break;
                            }
                            f += 1;
                        }
                        if sys == 0 {
                            let nahn = rd!(g_nahrane_veci) as c_int;
                            let mut ff = 1;
                            while ff <= nahn {
                                if gv[ff as usize].cislo == a as c_ushort {
                                    let mut tx = gv[ff as usize].x;
                                    let mut ty = gv[ff as usize].y;
                                    cc_get_si(&mut tx, &mut ty);
                                    gv[ff as usize].mie = rd!(g_miestnost);
                                    gv[ff as usize].x = tx;
                                    gv[ff as usize].y = ty;
                                    gv[ff as usize].ox = tx;
                                    gv[ff as usize].oy = ty;
                                    break;
                                }
                                ff += 1;
                            }
                        }
                    }
                    41 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        ptr::addr_of_mut!(g_dej)
                            .cast::<c_long>()
                            .add(a as usize)
                            .write(wa as c_long);
                    }
                    42 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        let cur = ptr::addr_of!(g_dej).cast::<c_long>().add(a as usize).read();
                        ptr::addr_of_mut!(g_dej)
                            .cast::<c_long>()
                            .add(a as usize)
                            .write(cur + 1);
                    }
                    43 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        let cur = ptr::addr_of!(g_dej).cast::<c_long>().add(a as usize).read();
                        ptr::addr_of_mut!(g_dej)
                            .cast::<c_long>()
                            .add(a as usize)
                            .write(cur - 1);
                    }
                    44 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        let mut wb: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wb, &mut por);
                        if ptr::addr_of!(g_dej).cast::<c_long>().add(a as usize).read()
                            == wa as c_long
                        {
                            wr!(pp_xx, (wb - 1) as c_ushort);
                            wr!(pp_jump, 1);
                        }
                    }
                    45 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        let mut wb: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wb, &mut por);
                        if ptr::addr_of!(g_dej).cast::<c_long>().add(a as usize).read()
                            < wa as c_long
                        {
                            wr!(pp_xx, (wb - 1) as c_ushort);
                            wr!(pp_jump, 1);
                        }
                    }
                    46 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        let mut wb: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wb, &mut por);
                        if ptr::addr_of!(g_dej).cast::<c_long>().add(a as usize).read()
                            > wa as c_long
                        {
                            wr!(pp_xx, (wb - 1) as c_ushort);
                            wr!(pp_jump, 1);
                        }
                    }
                    47 => wr!(pp_return, 0),
                    48 => wr!(pp_return, 1),
                    49 => {
                        let mut wa: c_ushort = 0;
                        let mut wb: c_ushort = 0;
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wb, &mut por);
                        draw_it_local(sc.as_ptr() as *const c_char, wa as u32, wb as u32);
                    }
                    50 => accomplished_local(),
                    51 => strata_zivota_local(),
                    52 => {
                        let mut b: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut b);
                    }
                    53 => set_font_local2(sc.as_ptr() as *const c_char),
                    54 => set_font_local2(cfg.font.as_ptr() as *const c_char),
                    55 => {
                        let mut wa: c_ushort = 0;
                        let mut wb: c_ushort = 0;
                        let mut wc: c_ushort = 0;
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        mov_part_c(
                            sx.as_ptr() as *const c_char,
                            zal.as_mut_ptr(),
                            zal.len() as c_int,
                            &mut por,
                        );
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wb, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wc, &mut por);
                        uloz_nazov_obrazku(
                            wa as u32,
                            zal.as_ptr() as *const c_char,
                            wb as u32,
                            wc as u32,
                        );
                    }
                    56 => {
                        let mut b: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut b);
                        stage_image_local(b as u32);
                    }
                    57 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        cfg.scan_x1 = a as u8;
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        cfg.scan_x2 = wa as u8;
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        cfg.scan_y1 = wa as u8;
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        cfg.scan_y2 = wa as u8;
                    }
                    58 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_c(
                            sx.as_ptr() as *const c_char,
                            sc.as_mut_ptr(),
                            sc.len() as c_int,
                            &mut por,
                        );
                    }
                    59 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_c(
                            sx.as_ptr() as *const c_char,
                            sc.as_mut_ptr(),
                            sc.len() as c_int,
                            &mut por,
                        );
                    }
                    60 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                    }
                    61 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                    }
                    62 => {
                        mov_part_c(
                            sx.as_ptr() as *const c_char,
                            zal.as_mut_ptr(),
                            zal.len() as c_int,
                            &mut por,
                        );
                        let nahn = rd!(g_nahrane_veci) as c_int;
                        let mut f = 1;
                        while f <= nahn {
                            if gv[f as usize].c[4] == zal[0] as u8 {
                                if zal[0] as u8 == b'Y' || zal[0] as u8 == b'y' {
                                    gv[f as usize].c[1] = b'A';
                                } else {
                                    gv[f as usize].c[1] = b'N';
                                }
                            }
                            f += 1;
                        }
                    }
                    63 => {
                        let mut wa: c_ushort = 0;
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        let nahn = rd!(g_nahrane_veci) as c_int;
                        let mut f = 1;
                        while f <= nahn {
                            if gv[f as usize].c[4] == wa as u8 {
                                gv[f as usize].obr = wa;
                                if m_tma == 0 {
                                    set_si_local(0, 0, 0, 0, 0);
                                    set_coords_local(0, 0, 0);
                                    set_ar_local(ptr::null_mut());
                                    cc_zhasni_vec(gv.as_mut_ptr().add(f as usize));
                                    cc_reprint_predmet();
                                }
                            }
                            f += 1;
                        }
                    }
                    64 => {
                        wr!(pp_wait_mode, 2);
                        wr!(pp_wait_left, 2);
                        return;
                    }
                    65 => {
                        decrease_palette_local(255, 1);
                        redraw3_local();
                        increase_palette_local(0, 255, 1);
                    }
                    66 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                    }
                    67 => {
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                    }
                    68 => {
                        let mut v: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut v);
                        pp_napis3_set_shadow(v as u8);
                    }
                    69 => {
                        let mut v: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut v);
                        pp_napis3_set_shadow_color(v as u8);
                    }
                    70 => {
                        let mut a: c_long = 0;
                        let mut wa: c_ushort = 0;
                        let mut wb: c_ushort = 0;
                        let mut wc: c_ushort = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wa, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wb, &mut por);
                        mov_part_num_c(sx.as_ptr() as *const c_char, &mut wc, &mut por);
                        cc_draw_menu_frame(a as c_int, wa as c_int, wb as c_int, wc as c_int);
                    }
                    71 => {
                        m_text_x = 110;
                        m_text_y = 110;
                        pp_new_draw(100, 100, 25, 15);
                        pp_napis3_print_shad(m_text_x, m_text_y, sc.as_ptr() as *const c_char, 1);
                        m_text_y = (m_text_y as c_int + CHARDY * 2) as c_ushort;
                        m_no_line = CHARDY as c_ushort;
                    }
                    72 => {
                        pp_pic_draw(35, 35, 1, 1);
                        let mut a: c_long = 0;
                        val(sc.as_ptr() as *const c_char, &mut a);
                        cc_put_obj_sprite(50, 50, a as c_ushort, 13);
                    }
                    73 => {
                        wr!(pp_wait_mode, 1);
                        wr!(pp_wait_cmd, 73);
                        return;
                    }
                    _ => {}
                }
                break;
            }
            cis += 1;
        }
        if !found {
            write_error_local(sx.as_ptr() as *const c_char);
        }
    } else {
        /* plain text token. */
        let sb = unsafe { CStr::from_ptr(sx.as_ptr()).to_bytes() };
        let yy = (m_text_y as c_int + m_lajn as c_int * m_no_line as c_int) as c_ushort;
        if m_center != 0 {
            if !sb.is_empty() {
                pp_napis3_print(m_text_x, yy, sx.as_ptr() as *const c_char);
            }
        } else {
            pp_napis3_print(m_text_x, yy, sx.as_ptr() as *const c_char);
            m_text_x = 100;
            m_lajn += 1;
        }
    }

    if g_pp_dbg != 0 {
        let sb = unsafe { CStr::from_ptr(sx.as_ptr()).to_string_lossy().into_owned() };
        eprintln!("[PP] after-switch: sx='{}' breaker={}", sb, rd!(pp_breaker));
    }
    /* END command finished the script. */
    if rd!(pp_breaker) != 0 {
        wr!(pp_close, 1);
        return;
    }
}

// TEST HOOK: drive the pouzi_predmet [TEXT] dialog directly.
#[no_mangle]
pub unsafe extern "C" fn cc_pp_probe(xx: c_ushort, steps: c_int) -> c_int {
    eprintln!(
        "[PP-PROBE] start buffer={} steps={} key_step={}",
        xx,
        steps,
        rd!(g_pp_key_step)
    );
    wr!(pp_num, 1);
    wr!(pp_z, 0);
    wr!(pp_return, pouzi_predmet_init(xx, 0));
    let mut i = 0;
    while i < steps {
        let before = rd!(pp_done);
        if rd!(g_pp_key_step) >= 0 && i == rd!(g_pp_key_step) {
            cc_pp_set_key(KB_ENTER);
        }
        pouzi_predmet_step();
        if before == 0 && rd!(pp_done) != 0 {
            eprintln!("[PP-PROBE] dialog done at step {}", i);
            break;
        }
        i += 1;
    }
    eprintln!(
        "[PP-PROBE] end: done={} close={} breaker={} lajn={} xx={}",
        rd!(pp_done),
        rd!(pp_close),
        rd!(pp_breaker),
        m_lajn,
        rd!(pp_xx)
    );
    0
}

// ---------------------------------------------------------------------------
// TX(ja,n) == g_tx[(ja)-1][(n)-1]  (siriel.h).  Returns a 'static pointer to
// the 21-byte translated cell.  n is the 1-based TX index (e.g. TX(g_ja,22)).
// g_tx is a plain `static`, so the borrow is 'static and no unsafe is needed
// beyond taking the pointer.
fn tx_ptr(ja: u8, n: u8) -> *const c_char {
    unsafe { &g_tx[(ja - 1) as usize][(n - 1) as usize] }.as_ptr() as *const c_char
}

// =====================================================================
// menu_init -- paint the inventory / pause overlay ONCE.
// Faithful port of MENU35.INC menu_init (game_menu_inventory.c:824).
// =====================================================================
#[no_mangle]
pub unsafe extern "C" fn menu_init() {
    /* reset overlay state for this entry */
    wr!(inv_init, 0);
    wr!(inv_done, 0);
    wr!(inv_result, 0);
    wr!(inv_direct_done, 0);
    wr!(inv_f, 1);

    /* Direct-use paths: no inventory overlay required.  A direct-use 'V'
    object may still carry a comment ([TEXT]); show it via the step-able
    dialog (pp_pending) driven by engine_step, instead of blocking here. */
    if rd!(g_mov) > 0 {
        let c0 = unsafe { &*ptr::addr_of!(g_vec) }[rd!(g_mov) as usize].c[0];
        if c0 == b'V' {
            wr!(pp_num, rd!(g_mov));
            wr!(pp_z, 0);
            wr!(pp_return, pouzi_predmet_init(rd!(g_mov) as c_ushort, 0));
            wr!(pp_pending, 1);
            return;
        } else if c0 != b'W' {
            /* Direct-use object (name first letter <> 'W' and <> 'V'): the
            Pascal menu_init() runs use_vec(mov) HERE to apply the
            object's effect immediately.  cc_use_vec() is the port of
            that LOAD235.PAS use_vec(). */
            cc_use_vec(rd!(g_mov));
            wr!(inv_direct_done, 1);
            return;
        }
    }

    /* --- Inventory overlay: paint it once --- */
    wr!(menu_x, 4);
    let mut status: u8 = 0;
    let mut zobral: u8 = 0;
    if g_inv_menu.is_null() {
        g_inv_menu = alloc_zeroed(Layout::new::<t_jxmenu_typ>()) as *mut t_jxmenu_typ;
    }
    init_jxmenu(g_inv_menu, 200, 170, 0, 15, 0, tx_ptr(rd!(g_ja), 25));
    size_jxmenu(g_inv_menu, 249, 149);
    first_jxmenu(g_inv_menu, 4);

    if rd!(g_mov) > 0 {
        /* place the pointed-at object into the inventory */
        let gmov = rd!(g_mov);
        let mut f: c_int = 1;
        while f <= 3 {
            if cc_own(f) == 0 {
                cc_set_own(f, gmov as u8);
                {
                    let gv = &mut *ptr::addr_of_mut!(g_vec);
                    gv[gmov as usize].mie = 2;
                    cc_zhasni_vec(gv.as_mut_ptr().add(gmov as usize));
                }
                status = 1;
                break;
            }
            f += 1;
        }
        if status == 0 {
            {
                let gv = &mut *ptr::addr_of_mut!(g_vec);
                cc_zhasni_vec(gv.as_mut_ptr().add(gmov as usize));
                gv[gmov as usize].mie = 2;
                let own1 = cc_own(1);
                let mut tx = gv[own1 as usize].x;
                let mut ty = gv[own1 as usize].y;
                cc_get_si(&mut tx, &mut ty);
                gv[own1 as usize].x = tx;
                gv[own1 as usize].y = ty;
                gv[own1 as usize].ox = tx;
                gv[own1 as usize].oy = ty;
                gv[own1 as usize].mie = rd!(g_miestnost);
            }
            cc_set_own(1, cc_own(2) as u8);
            cc_set_own(2, cc_own(3) as u8);
            cc_set_own(3, gmov as u8);
            cc_reprint_predmet();
        }
        zobral = 1;
    }

    /* save_scr(handles[2],200,170,256,160) -- single framebuffer, no-op */
    {
        let m = unsafe { &*g_inv_menu };
        let mut f: c_int = 1;
        while f <= 3 {
            let ownf = cc_own(f);
            if ownf == 0 {
                vloz_jxmenu(
                    260,
                    (f * 30 + 170) as c_ushort,
                    tx_ptr(rd!(g_ja), 26),
                    g_inv_menu,
                    0,
                );
            } else {
                let cislo = unsafe { &*ptr::addr_of!(g_vec) }[ownf as usize].cislo;
                let mut name = [0u8; 80];
                vrat_nazov(cislo, name.as_mut_ptr() as *mut c_char, name.len() as c_int);
                vloz_jxmenu(
                    260,
                    (f * 30 + 170) as c_ushort,
                    name.as_ptr() as *const c_char,
                    g_inv_menu,
                    0,
                );
            }
            f += 1;
        }
    }
    vloz_jxmenu(260, 290, tx_ptr(rd!(g_ja), 22), g_inv_menu, 0); /* Return */
    cc_draw_menu_frame(200, 170, 14, 8); /* old_frame.draw */
    draw_jxmenu3(g_inv_menu);

    /* sprite / char cells in the 3 inventory slots + the Return slot */
    {
        let m = unsafe { &*g_inv_menu };
        let mut f: c_int = 1;
        while f <= 3 {
            let ownf = cc_own(f);
            let dx = m.dat[f as usize].x as c_int - 30;
            let dy = m.dat[f as usize].y as c_int;
            if ownf == 0 {
                cc_put_char_cell(dx as c_uint, dy as c_uint, 45, 13);
            } else {
                let obr = unsafe { &*ptr::addr_of!(g_vec) }[ownf as usize].obr;
                cc_put_obj_sprite(dx as c_uint, dy as c_uint, obr, 13);
            }
            f += 1;
        }
        let dx = m.dat[4 as usize].x as c_int - 30;
        let dy = m.dat[4 as usize].y as c_int;
        cc_put_char_cell(dx as c_uint, dy as c_uint, 44, 13);
    }
    cc_draw_inventar();
    if zobral == 0 {
        first_jxmenu(g_inv_menu, 1);
    }

    inv_f = unsafe { &*g_inv_menu }.first as c_ushort;
    inv_init = 1;
    fb_expand();
}

// =====================================================================
// menu_step -- one menu tick: read a key, advance the cursor, commit.
// Faithful port of MENU35.INC menu_step (game_menu_inventory.c:921).
// =====================================================================
#[no_mangle]
pub unsafe extern "C" fn menu_step() {
    if rd!(inv_done) != 0 {
        return;
    }
    if g_inv_menu.is_null() {
        return;
    }

    /* hi_jxmenu(inv_f, ...) -- re-highlight the current selection */
    hi_jxmenu(rd!(inv_f), g_inv_menu);
    fb_expand();

    let k = engine_last_key();
    if k == 0 {
        return;
    }
    clear_key_buffer_local();
    /* normal_jxmenu(inv_f, ...) -- unhighlight the old selection */
    normal_jxmenu(rd!(inv_f), g_inv_menu);

    /* navigate up/down, wrapping when the menu is short.  jxmenu plays
    pust(0) (snd_credit) on each move. */
    if k == KB_UP1 || k == KB_UP2 || k == KB_UP3 || k == KB_UP4 || k == KB_UP5 {
        if rd!(inv_f) > 1 {
            wr!(inv_f, rd!(inv_f) - 1);
            pust(0);
        } else if unsafe { &*g_inv_menu }.pocet <= unsafe { &*g_inv_menu }.roll {
            wr!(inv_f, unsafe { &*g_inv_menu }.pocet as c_ushort);
            pust(0);
        }
    } else if k == KB_DOWN1 || k == KB_DOWN2 || k == KB_DOWN3 || k == KB_DOWN4 || k == KB_DOWN5 {
        if rd!(inv_f) < unsafe { &*g_inv_menu }.pocet as c_ushort {
            wr!(inv_f, rd!(inv_f) + 1);
            pust(0);
        } else if unsafe { &*g_inv_menu }.pocet <= unsafe { &*g_inv_menu }.roll {
            wr!(inv_f, 1);
            pust(0);
        }
    }

    /* a hotkey on a menu item jumps straight to it */
    {
        let m = unsafe { &*g_inv_menu };
        let pocet = m.pocet as c_int;
        let mut ff: c_int = 1;
        while ff <= pocet {
            if k == m.dat[ff as usize].k {
                wr!(inv_f, ff as c_ushort);
            }
            ff += 1;
        }
    }

    /* commit on Enter / Space / ESC */
    if k == KB_ENTER || k == KB_SPACE {
        wr!(inv_result, rd!(inv_f) as u8);
        wr!(inv_done, 1);
    } else if k == KB_ESC {
        wr!(inv_result, 0);
        wr!(inv_done, 1);
    }

    if rd!(inv_done) == 0 {
        return;
    }

    /* --- selection committed: mirror the original menu() handling --- */
    /* draw_scr(handles[2],200,170,256,160); kill_handle(handles[2]); */
    if rd!(inv_result) > 0 && rd!(inv_result) < 4 && cc_own(rd!(inv_result) as c_int) != 0 {
        let idx = cc_own(rd!(inv_result) as c_int);
        /* AKTIV35.PAS px=4 / py=2: the object is placed next to the avatar
        at (si.x+px, si.y+py) -- the SAME screen space as the object's
        activation zone (x1,y1,x2,y2). */
        let mut px: c_int = 0;
        let mut py: c_int = 0;
        cc_get_pxpy(&mut px, &mut py);
        /* place the selected item at the player */
        {
            let gv = &mut *ptr::addr_of_mut!(g_vec);
            let mut tx = gv[idx as usize].x;
            let mut ty = gv[idx as usize].y;
            cc_get_si(&mut tx, &mut ty);
            tx = (tx as c_int + px) as c_ushort;
            ty = (ty as c_int + py) as c_ushort;
            gv[idx as usize].x = tx;
            gv[idx as usize].y = ty;
            gv[idx as usize].ox = tx;
            gv[idx as usize].oy = ty;
        }
        /* item activation zone check */
        let activated = {
            let gv = &*ptr::addr_of!(g_vec);
            (gv[idx as usize].x as c_int > gv[idx as usize].x1 as c_int)
                && (gv[idx as usize].y as c_int > gv[idx as usize].y1 as c_int)
                && ((gv[idx as usize].x as c_int) < gv[idx as usize].x2 as c_int)
                && ((gv[idx as usize].y as c_int) < gv[idx as usize].y2 as c_int)
                && (gv[idx as usize].st == rd!(g_miestnost))
        };
        if activated {
            /* item activation: run the [TEXT] dialog step-by-step via
            engine_step (es_state=23) instead of blocking here. */
            wr!(
                pp_return,
                pouzi_predmet_init(rd!(inv_result) as c_ushort, 1)
            );
            wr!(pp_pending, 1);
        } else {
            /* not at the item's activation zone: drop it back */
            let mut tester: u8 = 0;
            let mut u: c_int = 1;
            while u <= 3 {
                if cc_own(u) == 0 {
                    tester = 1;
                }
                u += 1;
            }
            cc_zisti_vec();
            if rd!(g_mov) == 0 {
                tester = 1;
            }
            if tester != 0 {
                {
                    let gv = &mut *ptr::addr_of_mut!(g_vec);
                    gv[cc_own(rd!(inv_result) as c_int) as usize].mie = rd!(g_miestnost);
                }
                cc_set_own(rd!(inv_result) as c_int, 0);
            } else {
                let gmov = rd!(g_mov);
                {
                    let gv = &mut *ptr::addr_of_mut!(g_vec);
                    cc_zhasni_vec(gv.as_mut_ptr().add(gmov as usize));
                }
            }
        }
        /* shift inventory items down after a possible consumption */
        if cc_own(1) == 0 && cc_own(2) != 0 {
            cc_set_own(1, cc_own(2) as u8);
            cc_set_own(2, 0);
        }
        if cc_own(2) == 0 && cc_own(3) != 0 {
            cc_set_own(2, cc_own(3) as u8);
            cc_set_own(3, 0);
        }
        /* redraw the scene under the overlay */
        if rd!(m_tma) == 0 {
            cc_reprint_predmet();
            cc_draw_inventar();
        } else {
            redraw_local(1);
            increase_palette_local(0, 255, 10);
        }
    }
}
