//! game_menu_briefing — port of `siriel-c/src/c/game_menu_briefing.c`: the
//! level-start objective sub-menu (GAME.INC `briefing_init` / `briefing_step`),
//! engine state 30.
//!
//! Shows the level's objective text (MSG1..MSG5 read straight from the
//! selected level's block) and dismisses on Enter/Space/ESC.  Levels with no
//! objective text skip straight to gameplay (`briefing_done := true`).
//!
//! FAITHFULNESS CONTRACT
//!   * Load the selected level's block, read MSG1..MSG5, and draw the
//!     objective lines centred.  If no objective text, set briefing_done=1
//!     (skip).  Dismiss on Enter/Space/ESC.  The C `game_menu_briefing.c` is
//!     the reference; the Rust port must produce the same bytes / frames.
//!
//! ARCHITECTURE
//!   * Split out from `game_menu.c` so it can be ported to Rust as its own
//!     module one file at a time, without disturbing the other sub-menus that
//!     stay in `game_menu.c`.  The static no-op helpers
//!     (`clear_key_buffer_local` / `restore_font_local`) are re-declared here
//!     as file-local copies: `game_menu.c` keeps its own (used by the other
//!     sub-menus), this file keeps its own.  Internal linkage per TU => no
//!     symbol clash.
//!   * The build is MODULE-level: `rust=[...,"game_menu_briefing"]` drops the
//!     ENTIRE `game_menu_briefing.c` from the ref lib, so ALL its exports must
//!     be provided by Rust. `game_menu.c` still compiles the OTHER sub-menus.
//!   * The whole module is gated by `#![cfg(rust_game_menu_briefing)]`: when
//!     the module is still C, this file is inert and the C symbols win.

#![cfg(rust_game_menu_briefing)]
#![allow(dead_code)]
#![allow(unused)]

use core::ffi::{c_char, c_int, c_ushort};
use core::ptr;

// no_std seam: alloc-backed helpers.
#[cfg(feature = "no_std")]
use alloc::{string::ToString, vec, vec::Vec};

// ---- shared symbols -----------------------------------------------------
// Declared `extern "C"` so this links whether load235 is Rust or C, and
// regardless of which of these modules is currently ported.
extern "C" {
    // load235 globals.
    pub static mut g_level_dat: *const c_char;
    pub static mut g_old_level: u8;
    #[allow(private_interfaces)]
    pub static mut g_levely: *mut t_levels;

    // load235 single-block readers.
    pub fn load_level_block(
        dat: *const c_char,
        sub: *const c_char,
        buf: *mut u8,
        bufsz: c_int,
    ) -> c_int;
    pub fn level_field(
        buf: *const u8,
        field: *const c_char,
        out: *mut c_char,
        outsz: c_int,
    ) -> c_int;

    // fb_draw.
    pub fn fb_vfill(c: c_int);
    pub fn fb_vstr(x: c_int, y: c_int, s: *const c_char, fg: c_int, bg: c_int);
    pub fn fb_expand();

    // engine.
    pub fn engine_last_key() -> c_ushort;
}

const CHARDX: c_int = 8;
const CHARDY: c_int = 16;
const FBW: c_int = 640;

// MSGn field names (NUL-terminated).
const MSG1: [u8; 5] = [b'M', b'S', b'G', b'1', 0];
const MSG2: [u8; 5] = [b'M', b'S', b'G', b'2', 0];
const MSG3: [u8; 5] = [b'M', b'S', b'G', b'3', 0];
const MSG4: [u8; 5] = [b'M', b'S', b'G', b'4', 0];
const MSG5: [u8; 5] = [b'M', b'S', b'G', b'5', 0];

// DOS key words used by the briefing dismiss.
const KB_ESC: c_ushort = 0x011b;
const KB_ENTER: c_ushort = 0x1c0d;

// ---- t_level / t_levels -- the levely^ table (load235.rs TLevel / TLevels)
// Layout must match load235.rs exactly (engine.c allocates, load235 fills).
#[repr(C)]
#[derive(Copy, Clone)]
struct t_level {
    meno: [u8; 30],
    subor: [u8; 12],
}

#[repr(C)]
#[derive(Copy, Clone)]
struct t_levels {
    pocet: u16,
    lev: [t_level; 19],
}

// ---- State 30 briefing state --------------------------------------------
static mut briefing_started: u8 = 0;
static mut briefing_done: u8 = 0;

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

// strncpy(dst[16], src, 15) + dst[15]=0 -- mirrors the C sub[] construction.
unsafe fn copy_sub(dst: &mut [u8; 16], src: &[u8; 12]) {
    let mut m = 0usize;
    while m < 15 && m < src.len() && src[m] != 0 {
        dst[m] = src[m];
        m += 1;
    }
    dst[15] = 0;
}

// ---------------------------------------------------------------------------
// State 30: level-start objective (GAME.INC briefing_init / _step)
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn briefing_init() {
    // buf[MAXLEN_LEVEL + 1] -- load_level_block fills it (dekoduj(+2)).
    const MAXLEN_LEVEL: usize = 32767;
    let mut buf: Vec<u8> = vec![0u8; MAXLEN_LEVEL + 1];

    // msg[6][81] -- objective lines, indexed 1..5.
    let mut msg: [[u8; 81]; 6] = [[0u8; 81]; 6];

    // sub[16] -- the selected level's subor name.
    let mut sub: [u8; 16] = [0u8; 16];
    if ptr::addr_of!(g_old_level).read() >= 1 && ptr::addr_of!(g_old_level).read() <= 19 {
        let levely = ptr::addr_of!(g_levely).read();
        if !levely.is_null() {
            copy_sub(
                &mut sub,
                &(*levely).lev[ptr::addr_of!(g_old_level).read() as usize].subor,
            );
        }
    }

    // load the level block (dekoduj(+2)), NUL-terminate the scan.
    let n = load_level_block(
        ptr::addr_of!(g_level_dat).read(),
        sub.as_ptr() as *const c_char,
        buf.as_mut_ptr(),
        buf.len() as c_int,
    );

    // Read MSG1..MSG5 straight from the block.  level_field() copies the value
    // into msg[f] when the field is present (and writes out[0]=0 otherwise).
    let fields: [&[u8; 5]; 5] = [&MSG1, &MSG2, &MSG3, &MSG4, &MSG5];
    for fi in 1..=5 {
        let f = fi;
        msg[f][0] = 0; /* reset, like the C `msg[f][0] = '\0'` */
        if n > 0 {
            let slot: &mut [u8] = &mut msg[f];
            let outp: *mut c_char = slot.as_mut_ptr() as *mut c_char;
            let _ = level_field(
                buf.as_ptr(),
                fields[f - 1].as_ptr() as *const c_char,
                outp,
                81 as c_int,
            );
        }
    }

    let has_msg =
        msg[1][0] != 0 || msg[2][0] != 0 || msg[3][0] != 0 || msg[4][0] != 0 || msg[5][0] != 0;
    let subs = core::str::from_utf8(&sub)
        .unwrap_or("")
        .split('\0')
        .next()
        .unwrap_or("")
        .to_string();
    // std-only debug hook (no env under no_std).
    #[cfg(not(feature = "no_std"))]
    if std::env::var("DBG_BRIEF").is_ok() {
        eprintln!(
            "[DBG-BRIEF] n={} g_old_level={} sub={} has_msg={} msg1={:?} msg2={:?}",
            n,
            ptr::addr_of!(g_old_level).read(),
            subs,
            has_msg,
            core::str::from_utf8(&msg[1])
                .unwrap_or("")
                .split('\0')
                .next()
                .unwrap_or("")
                .to_string(),
            core::str::from_utf8(&msg[2])
                .unwrap_or("")
                .split('\0')
                .next()
                .unwrap_or("")
                .to_string()
        );
    }
    if has_msg {
        // clear_bitmap(screen) -- draw the objective on a fresh screen.
        fb_vfill(0);
        // printc(screen, f*(CHARDY*2)+150, msg[f], 15, 0) -- centre each line.
        for fi in 1..=5 {
            let f = fi;
            if msg[f][0] == 0 {
                continue;
            }
            let tw = c_strlen(&msg[f]) as c_int;
            let cx = (FBW / 2) - (tw * CHARDX / 2);
            let yp = (f as c_int * (CHARDY * 2)) + 150;
            let line: &[u8] = &msg[f];
            fb_vstr(cx, yp, line.as_ptr() as *const c_char, 15, 0);
        }
        briefing_done = 0;
    } else {
        briefing_done = 1; /* no objective text -> nothing to show */
    }

    // engine.c mirrors SI35.PAS: `if not briefing_started then begin
    // briefing_init; briefing_started := true; end;`.  The init sets its own
    // started flag so the init-once guard (briefing_init_done()) works like
    // the other sub-menus.
    briefing_started = 1;
    fb_expand();
}

#[no_mangle]
pub unsafe extern "C" fn briefing_step() {
    let k = engine_last_key();
    if briefing_done != 0 {
        return;
    }
    if k != 0 {
        clear_key_buffer_local();
        // a key-RELEASE word has bit 15 set and carries no character
        if (k & 0x8000) == 0 {
            if (k == KB_ENTER) || (k == KB_ESC) || (k == 0x3920) {
                briefing_done = 1;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Accessors used by engine.c's engine_step() state machine (state 30).
// These match the names declared in siriel.h so engine.c links with no edits.
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn briefing_finished() -> u8 {
    briefing_done
}

#[no_mangle]
pub unsafe extern "C" fn briefing_init_done() -> u8 {
    briefing_started
}

#[no_mangle]
pub unsafe extern "C" fn briefing_reset() {
    briefing_started = 0;
    briefing_done = 0;
}
