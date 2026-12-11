//! menu — port of `siriel-c/src/c/menu.c` (the C re-implementation of the
//! Siriel 3.5 INTRO MENU, a line-by-line translation of GAME.INC).
//!
//! It ports the two procedures that draw and drive the boot intro menu:
//!
//!   * `show_intro_page`  -- builds `me^.dat[1..pocet]` from GAME.INC and paints
//!     the version line, the "DISK: <meno_disku>" line and every menu item.
//!   * `choice_init`      -- one-shot navigation setup (ch_sel=1, cursor pos).
//!   * `choice_step`      -- one menu tick: blink the cursor, navigate up/down
//!     on arrow keys, jump to an item on its hotkey, commit on ESC/Enter/Space.
//!   * `choice_result`    -- 0 = ESC, else the 1-based selected index.
//!
//! FAITHFULNESS CONTRACT
//!   * The C `menu.c` is the reference. This port must reproduce the SAME
//!     menu structure (items, positions, DOS key words, navigation rules) and
//!     the SAME observable behaviour: same selection, same ESC/Enter/Space
//!     commit, same `menu_item_key` routing. The raster font is a skeleton
//!     (fb_draw) — the *logic* is what must match.
//!
//! ARCHITECTURE (why it is not a straight drop-in)
//!   * menu OWNS its navigation state. In C it is file-static (`me`, `ch_sel`,
//!     `ch_done`, `poloha`, `ch_lastkey`, `si_*`). Here it lives in a
//!     thread-safe `Mutex<MenuState>` behind a `OnceLock` — the same pattern the
//!     `sound` port uses. The state is *owned* by Rust, not read/written through
//!     flat engine globals.
//!   * ALL rendering is delegated to the still-C fb_draw / siriel primitives via
//!     `extern "C"` bridges: `cc_clear_bitmap`, `draw_it`, `cc_set_death_color`,
//!     `cc_draw_gif_block_pub`, `print_zoom_shadow`, `norm_it`, `fb_expand`,
//!     `init_charakter`, `karakter`, `cc_ar`.
//!   * `pust` (sound) and `engine_last_key` (engine) are also reached through
//!     `extern "C"` — so this works whether those modules are C or Rust.
//!
//! The 5 read-only globals it touches (`g_cfg.intro_obr`, `g_ja`, `g_meno_disku`,
//! `g_num_disks`, `g_version`) are read through `#[repr(C)]` replicas.

#![allow(dead_code)] // when menu is still C (rust_menu off) these are unused

use core::ffi::CStr;
use core::ffi::{c_char, c_int, c_uint, c_ushort};
use core::ptr;
#[cfg(not(feature = "no_std"))]
use std::sync::{Mutex, OnceLock};
// no_std seam: the engine core is single-threaded, so
// the Mutex below is a defensive guard only.  Provide a shim with the same
// lock()/unwrap()/Deref surface as std::sync::Mutex, backed by UnsafeCell +
// an AtomicBool guard (no poisoning, no threads).
#[cfg(feature = "no_std")]
use crate::modules::menu_sync_shim::Mutex;

// Reuse the sound port's `t_config` replica (pub, 1352 bytes, layout asserted).
use crate::modules::sound::TConfig;

// ---------------------------------------------------------------------------
// C-record replicas (must match the C layout byte-for-byte, hence #[repr(C)]).
// ---------------------------------------------------------------------------

// t_polozka = record meno:[64]; x,y,k: unsigned short; end;  (70 B, align 2).
#[repr(C)]
#[derive(Copy, Clone)]
struct TPolozka {
    meno: [c_char; 64],
    x: c_ushort,
    y: c_ushort,
    k: c_ushort,
}

impl Default for TPolozka {
    fn default() -> Self {
        TPolozka {
            meno: [0; 64],
            x: 0,
            y: 0,
            k: 0,
        }
    }
}

// t_menum_typ = record dat[6]: t_polozka; pocet: unsigned char; end;
#[repr(C)]
#[derive(Copy, Clone)]
struct TMenumTyp {
    dat: [TPolozka; 6],
    pocet: u8,
}

impl Default for TMenumTyp {
    fn default() -> Self {
        TMenumTyp {
            dat: [TPolozka::default(); 6],
            pocet: 0,
        }
    }
}

// The intro-menu + choice() navigation state (the C file-statics).  NOTE:
//   si_x / si_y / si_oldx / si_oldy / poloha are NOT menu state -- menu.c drives
//   them directly through the ENGINE globals (they are `EXTERN` in siriel.h,
//   defined in engine.c).  Storing them here (as the earlier port did) left the
//   engine's own si_x/si_y at 0, so the avatar froze at (0,0) instead of being
//   seeded at the intro-menu cursor.  They are now read/written through the
//   extern statics below, exactly as menu.c does.
struct MenuState {
    me: TMenumTyp,
    ch_sel: u8,      // current selection, 1..pocet
    ch_done: u8,     // a choice was committed
    ch_lastkey: u16, // last key seen by choice_step
    si_buf: u16,     // sir_buf = sir_nums-1 = 51
}

impl MenuState {
    fn zeroed() -> Self {
        MenuState {
            me: TMenumTyp::default(),
            ch_sel: 0,
            ch_done: 0,
            ch_lastkey: 0,
            si_buf: 0,
        }
    }
}

#[cfg(not(feature = "no_std"))]
fn state() -> &'static Mutex<MenuState> {
    static S: OnceLock<Mutex<MenuState>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(MenuState::zeroed()))
}

// no_std: single-threaded core — lazy-leak the singleton once (AtomicBool
// guard + raw pointer; edition 2021 allows the static-mut access in unsafe).
#[cfg(feature = "no_std")]
fn state() -> &'static Mutex<MenuState> {
    use core::sync::atomic::{AtomicBool, Ordering};
    static INIT: AtomicBool = AtomicBool::new(false);
    static mut PTR: *const Mutex<MenuState> = core::ptr::null();
    unsafe {
        if !INIT.load(Ordering::Relaxed) {
            PTR = alloc::boxed::Box::leak(alloc::boxed::Box::new(Mutex::new(MenuState::zeroed())))
                as *const Mutex<MenuState>;
            INIT.store(true, Ordering::Relaxed);
        }
        &*PTR
    }
}

// ---------------------------------------------------------------------------
// C globals / bridge functions we read (unsafe FFI).
// ---------------------------------------------------------------------------
extern "C" {
    static g_cfg: TConfig;
    static g_ja: c_char; /* active language index (1..num_lang) */
    static g_num_disks: c_ushort;
    static g_meno_disku: [c_char; 32];
    static g_version: [c_char; 64];
    static g_tx: [[[c_char; 21]; 27]; 2]; /* TX(ja,n) = g_tx[ja-1][n-1] */

    /* Engine globals the intro menu drives directly (menu.c reads/writes these
    -- they are EXTERN in siriel.h, defined in engine.c, NOT file-statics). */
    static mut si_x: c_ushort;
    static mut si_y: c_ushort;
    static mut si_oldx: c_ushort;
    static mut si_oldy: c_ushort;
    static mut poloha: u8;

    /* fb_draw.h / siriel.h / engine.c rendering bridges */
    fn cc_clear_bitmap();
    fn cc_set_death_color(num: c_int);
    fn cc_draw_gif_block_pub(kluc: *const c_char, fromx: c_int, fromy: c_int);
    fn draw_it(name: *const c_char, x: c_int, y: c_int);
    fn dat_block_size(sub: *const c_char, key: *const c_char) -> c_int;
    fn dat_load_array(sub: *const c_char, kluc: *const c_char, buf: *mut u8, bufsz: c_int)
        -> c_int;
    fn cc_fb_getpixel(x: c_int, y: c_int) -> u8;
    fn print_zoom_shadow(
        x: c_int,
        y: c_int,
        s: *const c_char,
        textcolor: u8,
        zoomx: c_int,
        zoomy: c_int,
        px: c_int,
        py: c_int,
        col: u8,
    );
    fn norm_it(meno: *const c_char, mx: c_int, my: c_int);
    fn fb_expand();
    fn cc_ar() -> *mut u8;
    fn init_charakter(
        chsizex: c_uint,
        chsizey: c_uint,
        chx: c_uint,
        chy: c_uint,
        chpoloha: c_uint,
        chbuf: c_uint,
        am: *mut u8,
    );
    fn karakter(
        chx: c_uint,
        chy: c_uint,
        choldx: c_uint,
        choldy: c_uint,
        chpoloha: c_uint,
        chbuf: c_uint,
        am: *mut u8,
    );

    /* sound (pust) + engine (engine_last_key) */
    fn pust(snd: c_int);
    fn engine_last_key() -> c_ushort;
}

// ---------------------------------------------------------------------------
// Small helpers.
// ---------------------------------------------------------------------------

fn read_cfg() -> TConfig {
    unsafe { ptr::addr_of!(g_cfg).read() }
}

fn read_ja() -> u8 {
    unsafe { *ptr::addr_of!(g_ja) as u8 }
}

fn read_num_disks() -> u16 {
    unsafe { *ptr::addr_of!(g_num_disks) }
}

// --- engine-global accessors the intro menu drives (menu.c's si_x/si_y/...) ---
// menu.c writes these directly to the C globals (they are EXTERN, not
// file-statics).  The engine reads the SAME globals to place the panak, so the
// menu must update them -- not a local copy.
unsafe fn rd_si_x() -> c_ushort {
    *ptr::addr_of!(si_x)
}
unsafe fn rd_si_y() -> c_ushort {
    *ptr::addr_of!(si_y)
}
unsafe fn rd_si_oldx() -> c_ushort {
    *ptr::addr_of!(si_oldx)
}
unsafe fn rd_si_oldy() -> c_ushort {
    *ptr::addr_of!(si_oldy)
}
unsafe fn rd_poloha() -> u8 {
    *ptr::addr_of!(poloha)
}
unsafe fn wr_si_x(v: c_ushort) {
    ptr::addr_of_mut!(si_x).write(v);
}
unsafe fn wr_si_y(v: c_ushort) {
    ptr::addr_of_mut!(si_y).write(v);
}
unsafe fn wr_si_oldx(v: c_ushort) {
    ptr::addr_of_mut!(si_oldx).write(v);
}
unsafe fn wr_si_oldy(v: c_ushort) {
    ptr::addr_of_mut!(si_oldy).write(v);
}
unsafe fn wr_poloha(v: u8) {
    ptr::addr_of_mut!(poloha).write(v);
}

// TX(ja,n) = the C string g_tx[ja-1][n-1] (NUL-terminated bytes).
fn tx_bytes(ja: u8, n: u8) -> &'static [u8] {
    unsafe {
        let elem: *const c_char =
            ptr::addr_of!(g_tx[ja as usize - 1][n as usize - 1]) as *const c_char;
        CStr::from_ptr(elem).to_bytes()
    }
}

// strncpy(dst, src, 63) + NUL-pad to 63 (mirrors the C `strncpy(..., 63)`).
// dst is a 64-byte field; dst[63] is left untouched, exactly like C.
fn copy_meno(dst: &mut [c_char; 64], src: &[u8]) {
    const N: usize = 63;
    let len = src.len();
    if len <= N {
        for i in 0..len {
            dst[i] = src[i] as c_char;
        }
        for i in len..N {
            dst[i] = 0;
        }
    } else {
        for i in 0..N {
            dst[i] = src[i] as c_char;
        }
    }
}

// Pointer to the first byte of a `[c_char; N]` field as a C string.
fn cstr_of(arr: &[c_char]) -> *const c_char {
    arr.as_ptr() as *const c_char
}

// ---------------------------------------------------------------------------
// Exported surface (menu.c) — identical C ABI.
// Guarded by cfg(rust_menu): when menu is still C, these are absent and the C
// ref lib provides the symbols instead.
// ---------------------------------------------------------------------------

/// show_intro_page (GAME.INC show_intro_page)
#[cfg(rust_menu)]
#[no_mangle]
pub extern "C" fn show_intro_page() {
    eprintln!("[DBG] show_intro_page called");
    let mut s = state().lock().unwrap();
    let ja = read_ja();
    let num_disks = read_num_disks();

    // reset the menu
    s.me = TMenumTyp::default();
    s.me.pocet = 1;

    // dat[1]: tx[ja,10] = "Game"
    copy_meno(&mut s.me.dat[1].meno, tx_bytes(ja, 10));
    s.me.dat[1].x = 270;
    s.me.dat[1].y = 150;
    s.me.dat[1].k = 0x2267;
    s.me.pocet += 1;

    // dat[2]: tx[ja,11] = "Info + Help"
    copy_meno(&mut s.me.dat[2].meno, tx_bytes(ja, 11));
    s.me.dat[2].x = 270;
    s.me.dat[2].y = 185;
    s.me.dat[2].k = 0x1769;
    s.me.pocet += 1;

    // dat[3]: tx[ja,12] = "Hi-scores"
    copy_meno(&mut s.me.dat[3].meno, tx_bytes(ja, 12));
    s.me.dat[3].x = 270;
    s.me.dat[3].y = 220;
    s.me.dat[3].k = 0x2368;
    s.me.pocet += 1;

    // dat[4]: 'DATADISK' -- only when more than one disk is installed
    if num_disks > 1 {
        copy_meno(&mut s.me.dat[4].meno, b"DATADISK\0");
        s.me.dat[4].x = 270;
        s.me.dat[4].y = 255;
        s.me.dat[4].k = 0x2064;
        s.me.pocet += 1;
    }

    // dat[pocet]: tx[ja,13] = "Quit"  (last item, no further inc)
    let last = s.me.pocet as usize;
    copy_meno(&mut s.me.dat[last].meno, tx_bytes(ja, 13));
    s.me.dat[last].x = 280;
    s.me.dat[last].y = 300;
    s.me.dat[last].k = 0x1071;

    // ---- paint order (GAME.INC show_intro_page) --------------------------
    // clear_bitmap(screen);
    unsafe { cc_clear_bitmap() };

    // draw_it(intro_obr, 0, 0) -- intro_obr='GTREEP' branch draws nothing.
    unsafe {
        draw_it(read_cfg().intro_obr.as_ptr() as *const c_char, 0, 0);
    }

    // set_death_color(13); draw_gif_block('GLOGO', 460, 100); set_death_color(256)
    //
    // NOTE on the key pointer: the C DAT reader (datx, both C and Rust) treats
    // `kluc` as a C string and matches it as a fixed 8-byte key. A bare
    // `"GLOGO".as_ptr()` is NOT reliably NUL-terminated in the Rust .rodata
    // layout -- the `&str` literal can be placed by the compiler immediately
    // next to the following literal with no terminator, so the C side reads
    // e.g. "GLOGO/tmp/glogo_rs.bin..." and the 8-byte match fails, making
    // cc_draw_gif_block_dat bail out (blksz<=0) and draw nothing. We therefore
    // hand it an explicit NUL-terminated, 8-byte-padded key buffer.
    const KLUC_GLOGO: [c_char; 6] = [
        b'G' as c_char,
        b'L' as c_char,
        b'O' as c_char,
        b'G' as c_char,
        b'O' as c_char,
        0,
    ];
    unsafe {
        cc_set_death_color(13);
        cc_draw_gif_block_pub(KLUC_GLOGO.as_ptr() as *const c_char, 460, 100);
        cc_set_death_color(256);
    }

    // print_zoom_shadow(version, 250, 20, 14, 2, 2, 3, 3, 0)
    unsafe {
        print_zoom_shadow(
            250,
            20,
            ptr::addr_of!(g_version) as *const c_char,
            14,
            2,
            2,
            3,
            3,
            0,
        );
    }

    // print_zoom_shadow('DISK: '+meno_disku, 230, 60, 11, 1, 2, 3, 3, 0)
    {
        let mut line: [c_char; 80] = [0; 80];
        let dk = unsafe { CStr::from_ptr(ptr::addr_of!(g_meno_disku) as *const c_char) }.to_bytes();
        let mut n: usize = 0;
        const PREFIX: &[u8] = b"DISK: ";
        for &b in PREFIX {
            if n < 80 {
                line[n] = b as c_char;
                n += 1;
            }
        }
        for &b in dk {
            if b == 0 {
                break;
            }
            if n < 79 {
                line[n] = b as c_char;
                n += 1;
            } else {
                break;
            }
        }
        line[n] = 0;
        unsafe {
            print_zoom_shadow(230, 60, cstr_of(&line), 11, 1, 2, 3, 3, 0);
        }
    }

    // norm_it(me^.dat[f]) for every item (normal, non-highlighted)
    let pocet = s.me.pocet as usize;
    for f in 1..=pocet {
        unsafe {
            norm_it(
                cstr_of(&s.me.dat[f].meno),
                s.me.dat[f].x as c_int,
                s.me.dat[f].y as c_int,
            );
        }
    }

    // Present the back buffer to frame_rgb (mirrors draw_state's fb_expand()).
    unsafe { fb_expand() };
}

/// hi_it(mex) -- print a menu item highlighted (color 12).
fn hi_it(x: c_int, y: c_int, meno: *const c_char) {
    unsafe { print_zoom_shadow(x, y, meno, 12, 2, 2, 3, 3, 0) };
}

/// choice_init (GAME.INC choice_init)
#[cfg(rust_menu)]
#[no_mangle]
pub extern "C" fn choice_init() {
    eprintln!("[DBG] choice_init called");
    let mut s = state().lock().unwrap();
    s.ch_lastkey = 0;
    s.ch_sel = 1;
    s.ch_done = 0;
    s.si_buf = 51; /* sir_buf = sir_nums-1 */
    /* GAME.INC choice_init writes the cursor position + pose to the ENGINE
    globals (menu.c drives si_x/si_y/si_oldx/si_oldy/poloha directly).
    ch_sel=1 -> me.dat[1]; the panak is drawn at (x-25, y+8). */
    let dx = s.me.dat[1].x - 25;
    let dy = s.me.dat[1].y + 8;
    unsafe {
        wr_poloha(0);
        wr_si_x(dx);
        wr_si_y(dy);
        wr_si_oldx(dx);
        wr_si_oldy(dy);
        // init_charakter(resx=16,resy=16, si.x, si.y, chpoloha=0, si.buf, ar^)
        init_charakter(
            16,
            16,
            rd_si_x() as c_uint,
            rd_si_y() as c_uint,
            rd_poloha() as c_uint,
            s.si_buf as c_uint,
            cc_ar(),
        );
    }
    // Present the back buffer (panak drawn next to the menu).
    unsafe { fb_expand() };
}

/// choice_step (GAME.INC choice_step)
#[cfg(rust_menu)]
#[no_mangle]
pub extern "C" fn choice_step() {
    eprintln!("[DBG] choice_step called");
    let mut s = state().lock().unwrap();
    if s.ch_done != 0 {
        return;
    }
    let pocet = s.me.pocet as usize;

    // si.oldx:=si.x;  si.oldy:=si.y;  (engine globals -- capture OLD position)
    // si.x:=me^.dat[ch_sel].x-25;  si.y:=me^.dat[ch_sel].y+8;
    // inc(poloha);  if poloha>35 then poloha:=0;  (engine global)
    unsafe {
        let ox = rd_si_x();
        let oy = rd_si_y();
        let dx = s.me.dat[s.ch_sel as usize].x - 25;
        let dy = s.me.dat[s.ch_sel as usize].y + 8;
        wr_si_x(dx);
        wr_si_y(dy);
        wr_si_oldx(ox);
        wr_si_oldy(oy);
        let p = rd_poloha();
        let p = if p > 35 { 0 } else { p + 1 };
        wr_poloha(p);
        // characteristic(si.x,si.y,si.oldx,si.oldy,poloha,si.buf,ar^)
        karakter(
            rd_si_x() as c_uint,
            rd_si_y() as c_uint,
            rd_si_oldx() as c_uint,
            rd_si_oldy() as c_uint,
            rd_poloha() as c_uint,
            s.si_buf as c_uint,
            cc_ar(),
        );
        // lock position for next step (re-record current as "old").
        wr_si_oldx(rd_si_x());
        wr_si_oldy(rd_si_y());
    }
    hi_it(
        s.me.dat[s.ch_sel as usize].x as c_int,
        s.me.dat[s.ch_sel as usize].y as c_int,
        cstr_of(&s.me.dat[s.ch_sel as usize].meno),
    );

    // k:=kkey2; -- read the pending key (choice_step consumes one per tick)
    let mut k = unsafe { engine_last_key() };
    if k != 0 {
        // norm_it(me^.dat[ch_sel]); -- redraw as normal BEFORE navigating
        unsafe {
            norm_it(
                cstr_of(&s.me.dat[s.ch_sel as usize].meno),
                s.me.dat[s.ch_sel as usize].x as c_int,
                s.me.dat[s.ch_sel as usize].y as c_int,
            );
        }
        // navigate up/down (playing the cue sound on each move)
        if (k == 0x4800 || k == 0x4b00) && s.ch_sel > 1 {
            unsafe { pust(0) };
            s.ch_sel -= 1;
        } else if (k == 0x4d00 || k == 0x5000) && (s.ch_sel as u16) < (pocet as u16) {
            unsafe { pust(0) };
            s.ch_sel += 1;
        }
        // hotkey jump: if this key matches any item, jump to it (and set k:=Enter)
        for fi in 1..=pocet {
            if k == s.me.dat[fi].k {
                s.ch_sel = fi as u8;
                // k := 0x1c0d (Enter) -- this is what commits the choice below
                k = 0x1c0d;
                break;
            }
        }
    }
    s.ch_lastkey = k;

    // commit on ESC / Enter / Space (plays the "selected" sound once).
    if k == 0x011b || k == 0x1c0d || k == 0x3920 {
        s.ch_done = 1;
        unsafe { pust(1) };
    }

    // Present the updated back buffer.
    unsafe { fb_expand() };
}

/// choice_result (GAME.INC choice_result)
#[cfg(rust_menu)]
#[no_mangle]
pub extern "C" fn choice_result() -> u8 {
    let s = state().lock().unwrap();
    if s.ch_lastkey == 0x011b {
        0
    } else {
        s.ch_sel
    }
}

/// exposed so engine.c can route by the selected item's DOS key word.
#[cfg(rust_menu)]
#[no_mangle]
pub extern "C" fn menu_item_key(f: c_int) -> c_ushort {
    let s = state().lock().unwrap();
    s.me.dat[f as usize].k
}

/// exposed so engine.c can auto-commit after the menu idles.
#[cfg(rust_menu)]
#[no_mangle]
pub extern "C" fn menu_ch_done() -> u8 {
    let s = state().lock().unwrap();
    s.ch_done
}
