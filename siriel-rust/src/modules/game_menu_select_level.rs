//! game_menu_select_level — port of `siriel-c/src/c/game_menu_select_level.c`:
//! the level-selector sub-menu (GAME.INC `select_level_init` / `select_level_step`),
//! engine **state 12**.
//!
//! The level selector: a boxed list of all levels + a BACK option.  Navigate
//! up/down (wrap-around), jump on a hotkey, commit on Enter / Space / ESC.
//! `sl_result` = chosen level (1..pocet-1), or 0 for BACK / ESC.
//!
//! This is a SPLIT-OUT of select_level from `game_menu.c` so it can be ported
//! to Rust as its own module (game_menu_select_level) one file at a time,
//! without disturbing the other sub-menus that stay in game_menu.c
//! (inventory / pouzi_predmet / menu_init).
//!
//! FAITHFULNESS CONTRACT
//!   * `game_menu_select_level.c` is the reference.  The box + level list must
//!     be painted exactly as the C `select_level_init` does (GLIST frame via
//!     `cc_draw_menu_frame`, then the items/title via `paint_menu_items`) and
//!     dismissed on the same keys, so engine.c state 12 observes
//!     select_level_done() / select_level_init_done() via the accessor pair;
//!     the transition to state 24 (password) / 30 (briefing) / 10 (back) is
//!     unchanged.
//!   * The items are drawn with `fb_vstr_nobg` (print_normal: lit pixels only,
//!     transparent background) so the GLIST frame interior shows through the
//!     glyphs — mirroring the C `print_normal` / `Printr` semantics.
//!
//! ARCHITECTURE
//!   * The build is MODULE-level: `rust=[...,"game_menu_select_level"]` drops
//!     the ENTIRE game_menu_select_level.c from the ref lib, so ALL its exports
//!     must be provided by Rust. `game_menu.c` (inventory / pouzi_predmet) is
//!     still C and keeps its own statics; this file keeps its own
//!     (`sl_menu` / `sl_f` / `sl_done` / `sl_result` / `sl_init`). Internal
//!     linkage per translation unit => no symbol clash.
//!   * The whole module is gated by `#![cfg(rust_game_menu_select_level)]`:
//!     when the module is still C, this file is inert and the C symbols win.

#![cfg(rust_game_menu_select_level)]
#![allow(dead_code)]
#![allow(unused)]
#![allow(non_upper_case_globals)]

use core::alloc::Layout;
// Raw allocator: `std::alloc` on desktop, the `alloc` crate under no_std
// (proof bin links `extern crate alloc`).
#[cfg(feature = "no_std")]
use alloc::alloc::alloc_zeroed;
use core::ffi::{c_char, c_int, c_ushort};
use core::ptr;
#[cfg(not(feature = "no_std"))]
use std::alloc::alloc_zeroed;

// ---- shared symbols (provided by engine.c / sound.c / fb_draw) --------
// Declared `extern "C"` so this links whether load235 is Rust or C, and
// regardless of which of these game_menu sub-menus is currently ported.
extern "C" {
    pub static mut g_ja: u8;

    // TX(ja,n) == g_tx[(ja)-1][(n)-1]  (siriel.h).
    pub static g_tx: [[[u8; 21]; 27]; 2];

    // TX3(ja,n) == g_tx3[(ja)-1][(n)-1]  (siriel.h).  tx3[] is the 81-byte
    // help-string table; TX3(g_ja,7) is the "press data disk" hint.
    pub static g_tx3: [[[u8; 81]; 12]; 2];

    // The level DAT + the levels table (siriel.h).  engine.c allocates
    // g_levely (calloc) and load235 fills it.
    #[allow(private_interfaces)]
    pub static mut g_levely: *mut t_levels;

    // menu_pointer : last chosen level (load235.c).
    pub static mut g_menu_pointer: u8;

    // fb_draw (fb_draw.h).
    pub fn cc_draw_menu_frame(x: c_int, y: c_int, dx: c_int, dy: c_int);
    pub fn fb_vfill(c: c_int);
    pub fn fb_vstr(x: c_int, y: c_int, s: *const c_char, fg: c_int, bg: c_int);
    pub fn fb_vstr_nobg(x: c_int, y: c_int, s: *const c_char, col: u8);
    pub fn fb_expand();

    // engine_last_key(): the pending DOS key word this tick (engine.c).
    pub fn engine_last_key() -> c_ushort;

    // sound (sound module).
    pub fn pust(snd: c_int);
}

// ---- constants --------------------------------------------------------
// CHARDX: the 8px DAT FMOD font tile advance (siriel.h / fb_draw.h).
const CHARDX: c_int = 8;
// CHARDY: the 16px menu tile height.
const CHARDY: c_int = 16;
// MENU_TITLE_FG: title + highlighted-item text colour.
const MENU_TITLE_FG: u8 = 15;

// DOS key words (JXVAR.PAS) used by the level-selector navigation / commit.
// Up: 0x4800 ArrowUp / 0x4b00 Ctrl-K / 0x4838 / 0x4b34 / 0x4a2d.
// Down: 0x5000 ArrowDown / 0x4d00 Ctrl-M / 0x5032 / 0x4d36 / 0x4e2b.
const KB_UP1: c_ushort = 0x4800;
const KB_UP2: c_ushort = 0x4b00;
const KB_UP3: c_ushort = 0x4838;
const KB_UP4: c_ushort = 0x4b34;
const KB_UP5: c_ushort = 0x4a2d;
const KB_DOWN1: c_ushort = 0x5000;
const KB_DOWN2: c_ushort = 0x4d00;
const KB_DOWN3: c_ushort = 0x5032;
const KB_DOWN4: c_ushort = 0x4d36;
const KB_DOWN5: c_ushort = 0x4e2b;
// Space 0x3920, Enter 0x1c0d, ESC 0x011b.
const KB_SPACE: c_ushort = 0x3920;
const KB_ENTER: c_ushort = 0x1c0d;
const KB_ESC: c_ushort = 0x011b;

// ---- t_polozka_menu / t_jxmenu_typ (JXMENU.PAS) ------------------------
// dat[1..64] is 1-based, so the buffer must hold index 64 (dat[0] unused).
// Layout must match siriel.h / game_menu_select_level.c exactly.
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

// ---- t_level / t_levels -- the levely^ table (siriel.h) ---------------
// typedef struct { char meno[30]; char subor[12]; } t_level;
// typedef struct { unsigned short pocet; t_level lev[19]; } t_levels;
#[repr(C)]
#[derive(Copy, Clone)]
struct t_level {
    meno: [u8; 30],
    subor: [u8; 12],
}

#[repr(C)]
#[derive(Copy, Clone)]
struct t_levels {
    pocet: c_ushort,
    lev: [t_level; 19],
}

// ---- State 12 level-selector state ------------------------------------
static mut sl_menu: *mut t_jxmenu_typ = ptr::null_mut();
static mut sl_f: c_ushort = 0;
static mut sl_done: u8 = 0;
static mut sl_result: u8 = 0;
static mut sl_init: u8 = 0;

// ---- TX / TX3 translation tables --------------------------------------
// TX(ja, n) == g_tx[(ja)-1][(n)-1]  (siriel.h).  Returns the translated cell
// up to its NUL terminator.  n is the 1-based TX index (e.g. TX(g_ja,22)).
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

// TX3(ja, n) == g_tx3[(ja)-1][(n)-1]  (siriel.h) -- the 81-byte help strings.
fn tx3_str(n1: usize) -> &'static [u8] {
    unsafe {
        let ja = g_ja as usize;
        let row = &g_tx3[ja - 1];
        let cell = &row[n1 - 1];
        let mut end = 0;
        while end < cell.len() && cell[end] != 0 {
            end += 1;
        }
        &cell[..end]
    }
}

// ---------------------------------------------------------------------------
// jxmenu primitives (JXMENU.PAS) -- 5x7-font stand-ins.  Static copies of the
// helpers game_menu.c keeps for the inventory overlay; internal linkage => no
// symbol clash with the C copies.
// ---------------------------------------------------------------------------

// draw one menu item; mirrors Pascal hi_jxmenu / normal_jxmenu, which call
// print_normal -> Printr: paint ONLY the lit glyph pixels in col2 (the
// highlighted item) / col1 (a normal item), with NO background fill.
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

// paint the menu items + title banner (NO box) -- mirrors the Pascal
// draw_jxmenu3(), which draws only the title + items ON TOP of the old_frame
// box drawn beforehand.
unsafe fn paint_menu_items(m: *mut t_jxmenu_typ, hi: c_int) {
    let me = &*m;

    // title banner ' '+meno+' ' centred on the top edge.
    // NOTE: use the C string length (c_strlen), NOT `me.meno.len()` (which is
    // the 64-byte array length).  Copying the whole backing array would pull in
    // the NUL padding and truncate the banner one char early -- that would make
    // `tw` 6 instead of 7 and shift `tx` by exactly 4px (half a DAT tile).
    let mut title = [0u8; 80];
    let mut n = 0usize;
    title[n] = b' ';
    n += 1;
    let ml = c_strlen(me.meno.as_ptr() as *const c_char) as usize;
    title[1..1 + ml].copy_from_slice(&me.meno[..ml]);
    n = 1 + ml;
    title[n] = b' ';
    n += 1;
    title[n] = 0;

    let tw = c_strlen(title.as_ptr() as *const c_char);
    let tx = me.x as c_int + (me.x1 as c_int / 2) - (tw * CHARDX / 2);
    // Pascal draws the title with print_normal (glyph-only, col2) -- no
    // background bar; the frame decoration sits behind it.  Mirror that.
    fb_vstr_nobg(
        tx,
        me.y as c_int + (CHARDY / 2),
        title.as_ptr() as *const c_char,
        MENU_TITLE_FG,
    );

    // items 1..pocet
    let pocet = me.pocet as c_int;
    for f in 1..=pocet {
        draw_menu_item(m, f, if f == hi { 1 } else { 0 });
    }
}

// init_jxmenu sets the box + palette + name.
unsafe fn init_jxmenu(
    m: *mut t_jxmenu_typ,
    x: c_ushort,
    y: c_ushort,
    col1: c_ushort,
    col2: c_ushort,
    col3: c_ushort,
    meno: *const c_char,
) {
    ptr::addr_of_mut!((*m).dat).write(core::mem::zeroed());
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
        c_strncpy(ptr::addr_of_mut!((*m).meno) as *mut c_char, meno, 64);
    }
}

// Append an item.  Mirrors vloz_jxmenu2: ' '+meno+' ' with the JxGRID tile
// layout, and returns via the implicit inc(pocet).
unsafe fn vloz_jxmenu2(meno: *const c_char, m: *mut t_jxmenu_typ, _k: c_ushort) {
    let m = &mut *m;
    if m.pocet < 64 {
        m.pocet += 1;
        let mut item = [0u8; 80];
        let mut n = 0usize;
        item[n] = b' ';
        n += 1;
        if !meno.is_null() {
            let mut p = meno;
            while !p.is_null() {
                let c = *p;
                if c == 0 {
                    break;
                }
                if n < item.len() - 2 {
                    item[n] = c as u8;
                    n += 1;
                }
                p = p.add(1);
            }
        }
        item[n] = b' ';
        n += 1;
        item[n] = 0;
        let idx = m.pocet as usize;
        m.dat[idx].x = m.x + 2 * CHARDX as c_ushort;
        m.dat[idx].y = m.y + CHARDY as c_ushort + (m.pocet as c_ushort) * CHARDY as c_ushort;
        c_strncpy(
            ptr::addr_of_mut!(m.dat[idx].meno) as *mut c_char,
            item.as_ptr() as *const c_char,
            64,
        );
        m.dat[idx].k = _k;
    }
}

// size_jxmenu sets the box size.
unsafe fn size_jxmenu(m: *mut t_jxmenu_typ, x: c_ushort, y: c_ushort) {
    ptr::addr_of_mut!((*m).x1).write(x);
    ptr::addr_of_mut!((*m).y1).write(y);
}

// first_jxmenu sets the default highlight.
unsafe fn first_jxmenu(m: *mut t_jxmenu_typ, num: u8) {
    ptr::addr_of_mut!((*m).first).write(num);
}

// c_strlen(s): length of a NUL-terminated byte string.
unsafe fn c_strlen(s: *const c_char) -> c_int {
    let mut i = 0usize;
    while !s.is_null() && *s.add(i) != 0 {
        i += 1;
    }
    i as c_int
}

// c_strncpy(dst[N], src, N): copy up to N bytes, NUL-terminating (dst is
// pre-zeroed so the trailing pad is implicit).
unsafe fn c_strncpy(dst: *mut c_char, src: *const c_char, n: usize) {
    let mut i = 0usize;
    while i < n {
        let b = if src.is_null() {
            0
        } else {
            ptr::addr_of!(*src.add(i)).read()
        };
        ptr::addr_of_mut!(*dst.add(i)).write(b);
        if b == 0 {
            break;
        }
        i += 1;
    }
}

// ---------------------------------------------------------------------------
// State 12: level selector (GAME.INC select_level_init / _step)
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn select_level_init() {
    let mut pocet_local: u8 = 0;

    /* fb_vfill(0); fb_vstr(160,380, TX3(g_ja,7), 14, 0); */
    fb_vfill(0);
    {
        let t = tx3_str(7); /* TX3(g_ja,7) */
        fb_vstr(160, 380, t.as_ptr() as *const c_char, 14, 0);
    }

    if sl_menu.is_null() {
        sl_menu = alloc_zeroed(Layout::new::<t_jxmenu_typ>()) as *mut t_jxmenu_typ;
    }

    /* init_jxmenu(200, 40, 0, 15, 0, "Level", sl_menu); */
    init_jxmenu(
        sl_menu,
        200,
        40,
        0,
        15,
        0,
        b"Level\0".as_ptr() as *const c_char,
    );

    /* for f:=1 to g_levely->pocet (<=63) do vloz_jxmenu2(lev[f].meno, ...) */
    if !g_levely.is_null() {
        let lp = ptr::addr_of!(*g_levely).read();
        pocet_local = lp.pocet as u8;
        let mut f: c_int = 1;
        while f <= lp.pocet as c_int && f <= 63 {
            let meno = lp.lev[f as usize].meno.as_ptr() as *const c_char;
            vloz_jxmenu2(meno, sl_menu, 0);
            f += 1;
        }
    }

    /* BACK option -- last item: '   ' + TX(g_ja,22) + ' '. */
    {
        let tx22 = tx_str(22); /* TX(g_ja,22) */
        let mut back = [0u8; 80];
        let mut n = 0usize;
        back[n] = b' ';
        n += 1;
        back[n] = b' ';
        n += 1;
        back[n] = b' ';
        n += 1;
        for &c in tx22 {
            if n < back.len() - 1 {
                back[n] = c;
                n += 1;
            } else {
                break;
            }
        }
        back[n] = b' ';
        n += 1;
        back[n] = 0;
        vloz_jxmenu2(back.as_ptr() as *const c_char, sl_menu, 0);
    }

    g_menu_pointer = 1;
    first_jxmenu(sl_menu, g_menu_pointer);
    size_jxmenu(sl_menu, 192, 288);

    sl_f = (*sl_menu).first as c_ushort;
    sl_done = 0;
    sl_result = 0;
    sl_init = 1;

    /* The box border + interior fill come from the GLIST menu frame
     * (old_frame.draw), layered UNDER the items/title.  Draw the frame
     * first, then the items+title on top -- the Pascal ordering
     * old_frame.draw(200,40,12,18) then draw_jxmenu3(). */
    cc_draw_menu_frame(200, 40, 12, 18);
    paint_menu_items(sl_menu, sl_f as c_int);
    fb_expand();

    let _ = pocet_local;
}

#[no_mangle]
pub unsafe extern "C" fn select_level_step() {
    if sl_done != 0 {
        return;
    }

    /* re-highlight current selection.  Do NOT repaint the gray box background
     * here: the GLIST frame interior (cc_draw_menu_frame, drawn at
     * select_level_init) is the real background.  We only redraw the title +
     * items on top of it (mirrors Pascal hi_jxmenu). */
    paint_menu_items(sl_menu, sl_f as c_int);
    fb_expand();

    let k = engine_last_key();
    if k != 0 {
        /* clear_key_buffer_local(): the C host drains the key buffer itself,
         * so there is nothing left to drain here (no-op). */

        let pocet = (*sl_menu).pocet as c_ushort;
        let roll = (*sl_menu).roll as c_ushort;

        /* navigate up/down, wrapping around the list.  jxmenu plays
        pust(0) (snd_credit) on each move. */
        if k == KB_UP1 || k == KB_UP2 || k == KB_UP3 || k == KB_UP4 || k == KB_UP5 {
            if sl_f > 1 {
                sl_f = sl_f.wrapping_sub(1);
                pust(0);
            } else if pocet <= roll {
                sl_f = pocet; /* wrap to last */
                pust(0);
            }
        } else if k == KB_DOWN1 || k == KB_DOWN2 || k == KB_DOWN3 || k == KB_DOWN4 || k == KB_DOWN5
        {
            if sl_f < pocet {
                sl_f = sl_f.wrapping_add(1);
                pust(0);
            } else if pocet <= roll {
                sl_f = 1; /* wrap to first */
                pust(0);
            }
        }

        /* hotkey jump: if this key matches any item, select it */
        {
            let pocet = (*sl_menu).pocet as c_int;
            for ff in 1..=pocet {
                if k == (*sl_menu).dat[ff as usize].k {
                    sl_f = ff as c_ushort;
                }
            }
        }

        /* commit on Enter / Space / ESC.  jxmenu plays pust(1) (snd_zober)
        on selection. */
        if k == KB_ENTER || k == KB_SPACE || k == KB_ESC {
            if k == KB_ESC {
                sl_result = 0; /* ESC */
            } else if sl_f < pocet {
                sl_result = sl_f as u8; /* level */
            } else {
                sl_result = 0; /* BACK chosen */
            }
            sl_done = 1;
            pust(1);
        }
    }
}

// ---------------------------------------------------------------------------
// Accessors used by engine.c's engine_step() state machine (state 12).
// These match the names declared in siriel.h so engine.c links with no edits.
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn select_level_done() -> u8 {
    sl_done
}

#[no_mangle]
pub unsafe extern "C" fn select_level_result() -> u8 {
    sl_result
}

// Init-once + reset accessors.  engine.c mirrors SI35.PAS: it calls the
// X_init() exactly once per entry (guarded by the *_init_done() flag), and
// resets the flag at each transition point so re-entering a state re-paints
// the menu fresh -- exactly as the Pascal sets sl_init:=false.
#[no_mangle]
pub unsafe extern "C" fn select_level_init_done() -> u8 {
    sl_init
}

#[no_mangle]
pub unsafe extern "C" fn select_level_reset() {
    sl_init = 0;
    sl_done = 0;
    sl_result = 0;
}
