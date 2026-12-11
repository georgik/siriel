//! game_menu_quit — port of `siriel-c/src/c/game_menu_quit.c`: the quit-level
//! confirmation sub-menu (GAME.INC `ano_nie2` / `quit_confirm_init` /
//! `quit_confirm_step`), engine state 13 -- the ESC "Quit? Yes/No" box.
//!
//! This is a SPLIT-OUT of the quit box from `game_menu.c` so it can be ported
//! to Rust as its own module, one file at a time, without disturbing the other
//! 7 sub-menus that stay in `game_menu.c`.
//!
//! FAITHFULNESS CONTRACT
//!   * `game_menu_quit.c` is the reference. The quit box must open on ESC,
//!     navigate the 2-item (Yes/No) menu with the same wrap-around rules, and
//!     commit with the same result semantics:
//!        ESC (0x011b)          -> quit_result = 2  (continue playing)
//!        Enter/Space (0x1c0d/  -> quit_result = quit_f (1 = Yes/quit, 2 = No)
//!        0x3920)
//!     The C side (engine.c state 13) observes quit_done / quit_result /
//!     quit_init via the accessor pair; the routing after the box closes
//!     (Yes -> state 12, No -> state 21) is unchanged.
//!
//! ARCHITECTURE
//!   * The build is MODULE-level: `rust=[...,"game_menu_quit"]` drops the
//!     ENTIRE game_menu_quit.c from the ref lib, so ALL its exports must be
//!     provided by Rust. `game_menu.c` (select_level / password / ...) is
//!     still C and keeps its OWN static copies of the jxmenu primitives; this
//!     file keeps its own static copies too. Internal linkage per translation
//!     unit => no symbol clash.
//!   * The whole module is gated by `#![cfg(rust_game_menu_quit)]`: when the
//!     module is still C, this file is inert and the C symbols win.

#![cfg(rust_game_menu_quit)]
#![allow(dead_code)]
#![allow(unused)]

use core::ffi::CStr;
use core::ffi::{c_char, c_int, c_ushort};
use core::ptr;
// Raw allocator: `std::alloc` on desktop, the `alloc` crate under no_std
// (proof bin links `extern crate alloc`). `Layout` stays `core::alloc`.
#[cfg(feature = "no_std")]
use alloc::alloc::alloc_zeroed;
#[cfg(not(feature = "no_std"))]
use std::alloc::alloc_zeroed;

// ---- shared symbols (provided by engine.c / sound.c / load235) ----------
// Declared `extern "C"` so this links whether load235 is Rust or C, and
// regardless of which of these modules is currently ported.
extern "C" {
    pub static g_tx: [[[u8; 21]; 27]; 2];
    pub static mut g_ja: u8;

    pub fn cc_draw_menu_frame(x: c_int, y: c_int, dx: c_int, dy: c_int);
    pub fn fb_expand();
    pub fn fb_vstr_nobg(x: c_int, y: c_int, s: *const c_char, col: u8);
    pub fn engine_last_key() -> c_ushort;
    pub fn pust(snd: c_int);
}

const CHARDX: c_int = 8;
const CHARDY: c_int = 16;
const MENU_TITLE_FG: u8 = 15;

// DOS key words used by the quit box navigation / commit.
const KB_ESC: c_ushort = 0x011b;
const KB_ENTER: c_ushort = 0x1c0d;

// ---- jxmenu_typ (JXMENU.PAS) -- the menu table the step-able routines ----
// build.  dat[1..64] 1-based, so the buffer must hold index 64.
#[repr(C)]
#[derive(Copy, Clone)]
struct t_polozka_menu {
    meno: [u8; 64],
    x: c_ushort,
    y: c_ushort,
    k: c_ushort,
}

#[repr(C)]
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

fn zero_jxmenu() -> t_jxmenu_typ {
    t_jxmenu_typ {
        dat: [t_polozka_menu {
            meno: [0u8; 64],
            x: 0,
            y: 0,
            k: 0,
        }; 64],
        pocet: 0,
        first: 0,
        vybrane: 0,
        roll: 0,
        posuv: 0,
        x: 0,
        y: 0,
        x1: 0,
        y1: 0,
        col1: 0,
        col2: 0,
        col3: 0,
        meno: [0u8; 64],
        draw_menu: 0,
    }
}

// ---- State 13 quit-box state --------------------------------------------
static mut quit_menu: *mut t_jxmenu_typ = ptr::null_mut();
static mut quit_f: c_ushort = 0;
static mut quit_done: u8 = 0;
static mut quit_result: u8 = 0;
static mut quit_init: u8 = 0;

// ---- TX translation table ------------------------------------------------
// TX(ja, n) == g_tx[(ja)-1][(n)-1]  (siriel.h).  Returns the translated cell
// up to its NUL terminator.  n is the 1-based TX index (e.g. TX(g_ja,13)).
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

// ---- strncpy(dst, src, n): copy up to n bytes, NUL-pad the rest ----------
unsafe fn c_strncpy(dst: *mut u8, src: *const c_char, n: usize) {
    let bytes = if src.is_null() {
        &[] as &[u8]
    } else {
        CStr::from_ptr(src).to_bytes()
    };
    let cnt = bytes.len().min(n);
    ptr::copy_nonoverlapping(bytes.as_ptr(), dst, cnt);
    ptr::write_bytes(dst.add(cnt), 0, n - cnt);
}

// ---- jxmenu primitives (JXMENU.PAS) -- 5x7-font stand-ins ----------------
// File-local static copies; game_menu.c keeps its own for the other menus.

unsafe fn init_jxmenu(
    x: c_ushort,
    y: c_ushort,
    col1: c_ushort,
    col2: c_ushort,
    col3: c_ushort,
    meno: *const c_char,
    m: *mut t_jxmenu_typ,
) {
    let mut mm = zero_jxmenu();
    mm.x = x;
    mm.y = y;
    mm.col1 = col1;
    mm.col2 = col2;
    mm.col3 = col3;
    mm.roll = 20;
    mm.posuv = 0;
    mm.pocet = 0;
    mm.first = 1;
    mm.draw_menu = 0;
    c_strncpy((&mut mm.meno).as_mut_ptr(), meno, mm.meno.len() - 1);
    *m = mm;
}

unsafe fn size_jxmenu(x: c_ushort, y: c_ushort, m: *mut t_jxmenu_typ) {
    let mm = &mut *m;
    mm.x1 = x;
    mm.y1 = y;
}

// Append an item: ' '+meno+' ' with the JxGRID layout, via the implicit
// inc(pocet).  Mirrors game_menu_quit.c vloz_jxmenu2 exactly.
unsafe fn vloz_jxmenu2(meno: *const c_char, m: *mut t_jxmenu_typ) {
    let mm = &mut *m;
    if (mm.pocet as usize) < 64 {
        let s = CStr::from_ptr(meno).to_bytes();
        let mut item = [0u8; 80];
        item[0] = b' ';
        let mut ni: usize = 1;
        let mut si: usize = 0;
        while si < s.len() && ni < item.len() - 2 {
            item[ni] = s[si];
            ni += 1;
            si += 1;
        }
        item[ni] = b' ';
        item[ni + 1] = 0;
        mm.pocet += 1; /* m->pocet++ (then dat[pocet]) */
        let pocet = mm.pocet as usize;
        let mx = mm.x;
        let my = mm.y;
        let d = &mut mm.dat[pocet];
        d.x = mx.wrapping_add((2 * CHARDX) as c_ushort);
        d.y = my.wrapping_add(
            (CHARDY as c_ushort).wrapping_add((pocet as c_ushort) * CHARDY as c_ushort),
        );
        c_strncpy(
            (&mut d.meno[0..]).as_mut_ptr(),
            item.as_ptr() as *const c_char,
            63,
        );
        d.k = 0;
    }
}

unsafe fn draw_menu_item(m: *const t_jxmenu_typ, f: c_int, hi: c_int) {
    let mm = &*m;
    let d = &mm.dat[f as usize];
    let col = if hi != 0 { mm.col2 } else { mm.col1 };
    fb_vstr_nobg(
        d.x as c_int,
        d.y as c_int,
        d.meno.as_ptr() as *const c_char,
        col as u8,
    );
}

// paint the menu items + title banner (NO box) -- mirrors draw_jxmenu3().
unsafe fn paint_menu_items(m: *const t_jxmenu_typ, hi: c_int) {
    let mm = &*m;
    let meno = CStr::from_ptr(mm.meno.as_ptr() as *const c_char).to_bytes();
    let mut title = [0u8; 80];
    let ml = meno.len();
    title[0] = b' ';
    for i in 0..ml {
        title[1 + i] = meno[i];
    }
    title[1 + ml] = b' ';
    title[2 + ml] = 0;
    let tw = (1 + ml + 1) as c_int; /* strlen(title) */
    let tx = mm.x as c_int + (mm.x1 as c_int) / 2 - (tw * CHARDX) / 2;
    fb_vstr_nobg(
        tx,
        mm.y as c_int + CHARDY / 2,
        title.as_ptr() as *const c_char,
        MENU_TITLE_FG,
    );
    let mut f = 1;
    while f <= mm.pocet as c_int {
        draw_menu_item(m, f, if f == hi { 1 } else { 0 });
        f += 1;
    }
}

// ---------------------------------------------------------------------------
// State 13: quit-level confirmation (GAME.INC ano_nie2)
// ---------------------------------------------------------------------------

// Build the wrapped item string ' '+content+' ' (matches the C yes[]/no[]
// construction in quit_confirm_init).
fn build_item(content: &[u8]) -> [u8; 80] {
    let mut buf = [0u8; 80];
    let mut n = 1usize;
    buf[0] = b' ';
    let mut i = 0usize;
    while i < content.len() && n < 78 {
        buf[n] = content[i];
        n += 1;
        i += 1;
    }
    buf[n] = b' ';
    buf[n + 1] = 0;
    buf
}

#[no_mangle]
pub unsafe extern "C" fn quit_confirm_init() {
    if quit_menu.is_null() {
        let layout = core::alloc::Layout::new::<t_jxmenu_typ>();
        quit_menu = alloc_zeroed(layout) as *mut t_jxmenu_typ;
    }
    // init_jxmenu(270, 180, 0, 15, 0, TX(g_ja,13)="Quit", quit_menu)
    init_jxmenu(
        270,
        180,
        0,
        15,
        0,
        tx_str(13).as_ptr() as *const c_char,
        quit_menu,
    );
    size_jxmenu(100, 100, quit_menu);

    // Yes  (TX(g_ja,23))
    {
        let yes = build_item(tx_str(23));
        vloz_jxmenu2(yes.as_ptr() as *const c_char, quit_menu);
    }
    // No   (TX(g_ja,24))
    {
        let no = build_item(tx_str(24));
        vloz_jxmenu2(no.as_ptr() as *const c_char, quit_menu);
    }
    size_jxmenu(64, 48, quit_menu);

    quit_f = (*quit_menu).first as c_ushort; /* default highlight = Yes */
    quit_done = 0;
    quit_result = 2; /* safe default = continue */
    quit_init = 1;

    // The GLIST frame border + interior fill (cc_draw_menu_frame), then the
    // items/title painted ON TOP (paint_menu_items) -- exactly as the C box.
    cc_draw_menu_frame(270, 180, 3, 3);
    paint_menu_items(quit_menu, quit_f as c_int);
    fb_expand();
}

#[no_mangle]
pub unsafe extern "C" fn quit_confirm_step() {
    if quit_done != 0 {
        return;
    }

    // Repaint ONLY the items/title on top of the GLIST frame (never the box).
    paint_menu_items(quit_menu, quit_f as c_int);
    fb_expand();

    let k = engine_last_key();
    if k != 0 {
        /* clear_key_buffer_local(): the C host drains the key buffer itself,
         * so there is nothing left to drain here (no-op). */
        let qm = &*quit_menu; /* read-only view of the built menu */

        /* navigate the 2-item menu, wrapping between Yes and No. */
        // up / left / up-page style keys: decrement (wrap to last item).
        if k == 0x4800 || k == 0x4b00 || k == 0x4838 || k == 0x4b34 || k == 0x4a2d {
            if quit_f as c_int > 1 {
                quit_f -= 1;
                pust(0);
            } else if (qm.pocet as c_int) <= (qm.roll as c_int) {
                quit_f = qm.pocet as c_ushort;
                pust(0);
            }
        }
        // down / right / page-down style keys: increment (wrap to first).
        else if k == 0x5000 || k == 0x4d00 || k == 0x5032 || k == 0x4d36 || k == 0x4e2b {
            if (quit_f as c_int) < (qm.pocet as c_int) {
                quit_f += 1;
                pust(0);
            } else if (qm.pocet as c_int) <= (qm.roll as c_int) {
                quit_f = 1;
                pust(0);
            }
        }

        /* commit. */
        if k == KB_ESC {
            quit_result = 2; /* ESC -> continue playing */
            quit_done = 1;
            pust(1);
        } else if k == KB_ENTER || k == 0x3920 {
            quit_result = quit_f as u8; /* 1=Yes(quit), 2=No(continue) */
            quit_done = 1;
            pust(1);
        }
    }
}

// ---------------------------------------------------------------------------
// Accessors used by engine.c's engine_step() state machine (state 13).
// These match the names declared in siriel.h so engine.c links with no edits.
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn quit_confirm_done() -> u8 {
    quit_done
}

#[no_mangle]
pub unsafe extern "C" fn quit_confirm_result() -> u8 {
    quit_result
}

#[no_mangle]
pub unsafe extern "C" fn quit_confirm_init_done() -> u8 {
    quit_init
}

#[no_mangle]
pub unsafe extern "C" fn quit_confirm_reset() {
    quit_init = 0;
    quit_done = 0;
    quit_result = 2;
}
