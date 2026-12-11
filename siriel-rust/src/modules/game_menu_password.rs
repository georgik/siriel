//! game_menu_password — port of `siriel-c/src/c/game_menu_password.c`:
//! the password-prompt sub-menu (GAME.INC `password_init` / `password_step`)
//! + the `level_needs_password()` marker detector, engine state 24.
//!
//! password_init() paints the 'Enter password:' prompt and the (empty) input
//! field; password_step() reads exactly one key per engine_step (printable
//! chars typed, backspace deletes, Enter/ESC submits and validates against
//! pw_password).  Correct -> pw_ok (gameplay, state 30); wrong / ESC -> back
//! to the level selector (state 12).
//!
//! level_needs_password() is the caller-supplied detector (called by
//! engine.c's state-24 dispatch BEFORE password_init): it loads the chosen
//! level's block, detects the '>' marker in [MENO], and fills pw_password
//! (and the caller's pw_out) with the upcased value.  It reaches into the
//! (already-portable) load235 readers (load_level_block / level_field /
//! out_string / upcased).
//!
//! This is a SPLIT-OUT of password + level_needs_password from `game_menu.c`
//! so it can be ported to Rust as its own module (game_menu_password) one
//! file at a time, without disturbing the other sub-menus that stay in
//! `game_menu.c`.
//!
//! FAITHFULNESS CONTRACT
//!   * `game_menu_password.c` is the reference.  The prompt/field must be
//!     painted exactly as the C `password_init` does and the key handling
//!     (type / backspace / submit / validate) must match `password_step`
//!     byte-for-byte, so engine.c state 24 observes password_done() /
//!     password_init_done() via the accessor pair; the transition back to
//!     the level selector (wrong/ESC) or to gameplay (correct) is unchanged.
//!
//! ARCHITECTURE
//!   * The build is MODULE-level: `rust=[...,"game_menu_password"]` drops the
//!     ENTIRE game_menu_password.c from the ref lib, so ALL its exports must
//!     be provided by Rust. `game_menu.c` (select_level / ...) is still C
//!     and keeps its own statics; this file keeps its own (pw_*). Internal
//!     linkage per translation unit => no symbol clash.
//!   * The whole module is gated by `#![cfg(rust_game_menu_password)]`: when
//!     the module is still C, this file is inert and the C symbols win.

#![cfg(rust_game_menu_password)]
#![allow(dead_code)]
#![allow(unused)]
#![allow(non_upper_case_globals)]

use core::ffi::{c_char, c_int, c_ushort};
use core::ptr;

// no_std seam: alloc-backed helpers.
#[cfg(feature = "no_std")]
use alloc::{string::ToString, vec, vec::Vec};

// ---- shared symbols ---------------------------------------------------
// Declared `extern "C"` so this links whether load235 is Rust or C, and
// regardless of which of these game_menu sub-menus is currently ported.
extern "C" {
    pub static mut g_ja: u8;

    // TX(ja,n) == g_tx[(ja)-1][(n)-1]  (siriel.h).
    pub static g_tx: [[[u8; 21]; 27]; 2];

    // The config record (siriel.h t_config).  Only zvukovy_subor /
    // snd_strata are read here, but the full layout is replicated so the
    // field offsets are correct.
    #[allow(private_interfaces)]
    pub static mut g_cfg: t_config;

    // The level DAT + the levels table (siriel.h).
    #[allow(private_interfaces)]
    pub static g_level_dat: *const c_char;
    #[allow(private_interfaces)]
    pub static mut g_levely: *mut t_levels;
    pub static mut g_old_level: u8;

    // fb_draw (fb_draw.h).
    pub fn tprint_draw(
        s: *const c_char,
        x: c_int,
        y: c_int,
        text_color: u8,
        px: c_int,
        py: c_int,
        shadow_color: u8,
        center: c_int,
        shadow: c_int,
    );
    pub fn fb_expand();

    // engine_last_key(): the pending DOS key word this tick (engine.c).
    pub fn engine_last_key() -> c_ushort;

    // load235 (load235.c) — DAT/level block readers.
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
    pub fn out_string(s: *mut c_char, sz: c_int) -> *mut c_char;
    pub fn upcased(s: *mut c_char);

    // sound (sound module).
    pub fn pust(snd: c_int);
    pub fn reload_sound(num: c_int, datfile: *const c_char, meno_hlavy: *const c_char);
}

// ---- constants --------------------------------------------------------
// DOS key words (JXVAR.PAS) used by the password field.
const KB_ESC: c_ushort = 0x011b;
const KB_ENTER: c_ushort = 0x1c0d;
const KB_BACK: c_ushort = 0x3308;

// MAXLEN_LEVEL (siriel.h): the decoded level-block buffer this module holds.
const MAXLEN_LEVEL: usize = 32767;

// ---- t_level / t_levels (siriel.h) ------------------------------------
// typedef struct { char  meno[30];  char  subor[12]; } t_level;
// typedef struct { unsigned short pocet; t_level lev[19]; } t_levels;
#[repr(C)]
struct t_level {
    meno: [u8; 30],
    subor: [u8; 12],
}

#[repr(C)]
struct t_levels {
    pocet: c_ushort,
    lev: [t_level; 19],
}

// ---- t_config (siriel.h) -- full layout so field offsets match --------
// (identical #[repr(C)] replica to game_menu_show_hi_score.rs)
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

// ---- State 24 password state ------------------------------------------
static mut pw_password: [u8; 64] = [0; 64];
static mut pw_field: [u8; 32] = [0; 32];
static mut pw_init: u8 = 0;
static mut pw_done: u8 = 0;
static mut pw_ok: u8 = 0;

// ---- TX translation table ------------------------------------------------
// TX(ja, n) == g_tx[(ja)-1][(n)-1]  (siriel.h).  Returns the translated cell
// up to its NUL terminator.  n is the 1-based TX index (e.g. TX(g_ja,17)).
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

// ---- small string helpers (faithful to the C stdlib calls) ------------
fn c_strlen(s: &[u8]) -> c_int {
    let mut i = 0;
    while i < s.len() && s[i] != 0 {
        i += 1;
    }
    i as c_int
}

fn c_strcmp(a: &[u8], b: &[u8]) -> c_int {
    let mut i = 0;
    loop {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return (x as c_int) - (y as c_int);
        }
        if x == 0 {
            return 0;
        }
        i += 1;
    }
}

// strncpy(dst, src, n): copy up to n bytes, NUL-terminating (dst is
// pre-zeroed so the trailing pad is implicit).
fn c_strncpy(dst: &mut [u8], src: &[u8], n: usize) {
    let mut i = 0;
    while i < n {
        let b = src.get(i).copied().unwrap_or(0);
        dst[i] = b;
        if b == 0 {
            break;
        }
        i += 1;
    }
}

// upcase a..z in place (load235 upcased) — stops at the NUL terminator.
fn upcased_in_place(s: &mut [u8]) {
    for b in s.iter_mut() {
        if *b == 0 {
            break;
        }
        if *b >= b'a' && *b <= b'z' {
            *b = *b - b'a' + b'A';
        }
    }
}

// Build 'a' + 'b' + 'c' into dst, each capped at the remaining space
// (game_menu_password.c cat3: tx[ja,18]+tx[ja,16]+' !' etc.).
fn cat3(a: &[u8], b: &[u8], c: &[u8], dst: &mut [u8]) {
    dst[0] = 0;
    let mut pos = 0usize;
    for &ch in a {
        if pos >= dst.len() - 1 {
            break;
        }
        dst[pos] = ch;
        pos += 1;
    }
    dst[pos] = 0;
    for &ch in b {
        if pos >= dst.len() - 1 {
            break;
        }
        dst[pos] = ch;
        pos += 1;
    }
    dst[pos] = 0;
    for &ch in c {
        if pos >= dst.len() - 1 {
            break;
        }
        dst[pos] = ch;
        pos += 1;
    }
    dst[pos] = 0;
}

// clear_key_buffer_local(): the C host drains the key buffer itself, so
// there is nothing left to drain here (no-op).  Mirrors game_menu_password.c.
fn clear_key_buffer_local() {}

// ---------------------------------------------------------------------------
// state 24: level_needs_password (GAME.INC) -- the '>'-marker detector.
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn level_needs_password(
    level: u8,
    pw_out: *mut c_char,
    pw_sz: c_int,
) -> c_int {
    ptr::addr_of_mut!(g_old_level).write(level);
    ptr::addr_of_mut!(pw_password).write([0u8; 64]);
    if !pw_out.is_null() && pw_sz > 0 {
        ptr::addr_of_mut!(*pw_out).write(0);
        ptr::addr_of_mut!(*pw_out.add(pw_sz as usize - 1)).write(0);
    }

    // sub = g_levely->lev[level].subor  (up to sizeof(sub)-1 bytes)
    let mut sub: [u8; 16] = [0; 16];
    if (level as i32) >= 1 && (level as i32) <= 19 {
        if !g_levely.is_null() {
            let levels = ptr::addr_of!(*g_levely).read();
            let li = level as usize;
            if li < levels.lev.len() {
                let subor = levels.lev[li].subor;
                let nsub = sub.len() - 1;
                c_strncpy(&mut sub, &subor, nsub);
            }
        }
    }
    sub[sub.len() - 1] = 0;
    if sub[0] == 0 {
        return 0;
    }

    // Heap-allocate the level-block buffer (same pattern as engine_cc.rs's
    // state-22 next-level load). A 32 KB STACK array here would overflow the
    // embedded render task's stack; the heap is PSRAM-backed and proven (the
    // engine already allocates far larger Vecs). Vec/vec! are in scope on both
    // desktop (std prelude) and no_std (alloc import above).
    let mut buf: Vec<u8> = vec![0u8; MAXLEN_LEVEL + 1];
    let n = load_level_block(
        g_level_dat,
        sub.as_ptr() as *const c_char,
        buf.as_mut_ptr(),
        buf.len() as c_int,
    );
    // std-only debug hook (no env under no_std).
    #[cfg(not(feature = "no_std"))]
    if std::env::var("ENGINE_DEBUG").is_ok() {
        let sub_s =
            unsafe { core::ffi::CStr::from_ptr(sub.as_ptr() as *const c_char) }.to_string_lossy();
        eprintln!(
            "[PW] level_needs_password level={} sub='{}' -> n={}",
            level, sub_s, n
        );
    }
    if n <= 0 {
        return 0;
    }

    // level_field(buf, "MENO", meno, sizeof(meno))
    let mut meno: [u8; 80] = [0; 80];
    let found = level_field(
        buf.as_ptr(),
        b"MENO\0".as_ptr() as *const c_char,
        meno.as_mut_ptr() as *mut c_char,
        meno.len() as c_int,
    );
    if found != 0 && meno[0] == b'>' as u8 {
        // pw := out_string([MENO])  (strip the leading '>'), then upcased.
        let mut pw: Vec<u8> = meno.to_vec();
        if !pw.is_empty() {
            pw.remove(0);
        }
        upcased_in_place(&mut pw);

        // pw_password := pw
        let store_n = c_strlen(&pw).min((pw_password.len() as c_int) - 1) as usize;
        {
            let mut pp = ptr::addr_of!(pw_password).read();
            pp[..store_n].copy_from_slice(&pw[..store_n]);
            pp[store_n] = 0;
            ptr::addr_of_mut!(pw_password).write(pp);
        }

        // pw_out := pw  (caller's buffer)
        if !pw_out.is_null() && pw_sz > 0 {
            let plen = c_strlen(&pw) as usize;
            let maxc = (pw_sz - 1).max(0) as usize;
            let cnt = plen.min(maxc);
            for i in 0..cnt {
                ptr::addr_of_mut!(*pw_out.add(i)).write(pw[i] as c_char);
            }
            ptr::addr_of_mut!(*pw_out.add(cnt)).write(0);
        }
        return 1;
    }
    0
}

// ---------------------------------------------------------------------------
// state 24: password_init / password_step  (GAME.INC)
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn password_init() {
    // prompt = TX(g_ja,17) + TX(g_ja,16) + ':'  -- 'Enter password:'
    let mut prompt: [u8; 64] = [0; 64];
    let mut n = 0usize;
    for &c in tx_str(17) {
        if n < prompt.len() - 1 {
            prompt[n] = c;
            n += 1;
        } else {
            break;
        }
    }
    for &c in tx_str(16) {
        if n < prompt.len() - 1 {
            prompt[n] = c;
            n += 1;
        } else {
            break;
        }
    }
    if n < prompt.len() - 1 {
        prompt[n] = b':';
        n += 1;
    }
    prompt[n] = 0;
    // tprint_draw(prompt, 0, 400, 15, 2, 2, 0, 1, 1)  -- 'Enter password:'
    tprint_draw(prompt.as_ptr() as *const c_char, 0, 400, 15, 2, 2, 0, 1, 1);

    // pw_field = '<'  (single placeholder)
    ptr::addr_of_mut!(pw_field).write({
        let mut f = [0u8; 32];
        f[0] = b'<';
        f
    });
    // tprint_draw(pw_field, 0, 420, 14, 2, 2, 0, 1, 0)  -- field, centred
    tprint_draw(
        ptr::addr_of!(pw_field).read().as_ptr() as *const c_char,
        0,
        420,
        14,
        2,
        2,
        0,
        1,
        0,
    );

    pw_init = 1;
    pw_done = 0;
    pw_ok = 0;
    fb_expand();
}

#[no_mangle]
pub unsafe extern "C" fn password_step() {
    if pw_done != 0 {
        return;
    }

    let k = engine_last_key();
    if k != 0 {
        clear_key_buffer_local();

        // ignore key-RELEASE words (bit 15 set) -- they carry no char
        if (k & 0x8000) == 0 {
            let c = (k & 0xFF) as u8;
            let mut field = ptr::addr_of!(pw_field).read();
            let len = c_strlen(&field) as i32;

            // printable char: replace the trailing placeholder, add a new
            if k != KB_ESC
                && k != KB_BACK
                && k != KB_ENTER
                && (c >= b' ' && c <= b'~')
                && len <= 10
                && k != 0x4800
                && k != 0x5000
                && k != 0x4b00
                && k != 0x4d00
            {
                tprint_draw(field.as_ptr() as *const c_char, 0, 420, 0, 2, 2, 0, 1, 0); /* erase */
                field[len as usize - 1] = c; /* replace placeholder */
                field[len as usize] = b'<'; /* new placeholder */
                field[len as usize + 1] = 0;
                tprint_draw(field.as_ptr() as *const c_char, 0, 420, 14, 2, 2, 0, 1, 0);
            /* redraw */
            } else if k != KB_ESC && k != KB_BACK && k != KB_ENTER {
                tprint_draw(field.as_ptr() as *const c_char, 0, 420, 14, 2, 2, 0, 1, 0);
                /* refresh */
            }

            // backspace
            if k == KB_BACK {
                let len = c_strlen(&field) as i32;
                if len > 1 {
                    tprint_draw(field.as_ptr() as *const c_char, 0, 420, 0, 2, 2, 0, 1, 0); /* erase */
                    field[len as usize - 2] = b'<'; /* drop one typed char */
                    field[len as usize - 1] = 0;
                    tprint_draw(field.as_ptr() as *const c_char, 0, 420, 14, 2, 2, 0, 1, 0);
                /* redraw */
                } else {
                    tprint_draw(b"<\0".as_ptr() as *const c_char, 0, 420, 14, 2, 2, 0, 1, 0);
                }
            } else if k == KB_ENTER || k == KB_ESC {
                tprint_draw(field.as_ptr() as *const c_char, 0, 420, 0, 2, 2, 0, 1, 0); /* erase */
                if k == KB_ESC {
                    field[0] = 0; /* empty */
                } else {
                    let l = c_strlen(&field) as i32; /* drop trailing placeholder */
                    if l > 0 {
                        field[l as usize - 1] = 0;
                    }
                }
                tprint_draw(field.as_ptr() as *const c_char, 0, 420, 14, 2, 2, 0, 1, 0);

                // case-insensitive compare against pw_password
                upcased_in_place(&mut field);
                let pw_pw = ptr::addr_of!(pw_password).read();
                let mut pw_cmp: [u8; 64] = [0; 64];
                let ncpy = pw_cmp.len() - 1;
                c_strncpy(&mut pw_cmp, &field, ncpy);
                let same = c_strcmp(&pw_cmp, &pw_pw) == 0;
                ptr::addr_of_mut!(pw_ok).write(same as u8);
                ptr::addr_of_mut!(pw_done).write(1);
                if same {
                    let mut msg: [u8; 96] = [0; 96];
                    cat3(tx_str(18), tx_str(16), b" !", &mut msg);
                    // napis2.print_col(0,440,msg,12) -- 'Correct password !'
                    tprint_draw(msg.as_ptr() as *const c_char, 0, 440, 12, 2, 2, 0, 1, 0);
                    pust(0);
                } else {
                    let mut msg: [u8; 96] = [0; 96];
                    cat3(tx_str(19), tx_str(16), b" !", &mut msg);
                    // napis2.print_col(0,440,msg,12) -- 'Incorrect password !'
                    tprint_draw(msg.as_ptr() as *const c_char, 0, 440, 12, 2, 2, 0, 1, 0);
                    let cfg = ptr::addr_of!(g_cfg).read();
                    reload_sound(
                        3,
                        cfg.zvukovy_subor.as_ptr() as *const c_char,
                        cfg.snd_strata.as_ptr() as *const c_char,
                    );
                    pust(3);
                }
            }

            // write the (possibly modified) field back
            ptr::addr_of_mut!(pw_field).write(field);
        }
    }
    fb_expand();
}

// ---------------------------------------------------------------------------
// Accessors used by engine.c's engine_step() state machine (state 24).
// These match the names declared in siriel.h so engine.c links with no edits.
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn password_done() -> u8 {
    pw_done
}

#[no_mangle]
pub unsafe extern "C" fn password_ok() -> u8 {
    pw_ok
}

#[no_mangle]
pub unsafe extern "C" fn password_init_done() -> u8 {
    pw_init
}

#[no_mangle]
pub unsafe extern "C" fn password_reset() {
    ptr::addr_of_mut!(pw_init).write(0);
    ptr::addr_of_mut!(pw_done).write(0);
    ptr::addr_of_mut!(pw_ok).write(0);
}
