const MIE_Y: usize = 26;                    /* st.mie row bound   (0..26)      */
const MAX_PRIECHODY: usize = 64;            /* g_priechody[] bound (siriel.h)  */
const MAX_VYTAHY: usize = 32;               /* g_lift[] bound    (siriel.h)     */

// ---------------------------------------------------------------------------
// C-record replicas (must match the C layout byte-for-byte, hence #[repr(C)]).
// These structs are all-zeroable (no bool/char/reference fields), so a zeroed
// value is a valid instance -- see the Default impls below.
// ---------------------------------------------------------------------------

// predmet -- the Siriel on-screen object record (vec_ext.h). 316 bytes,
// __attribute__((packed)); natural #[repr(C)] matches because every field is
// already aligned and the total (316) is even.  Avoids packed-field hazards.
#[repr(C)]
#[derive(Copy, Clone)]
struct TPredmet {
    len: u8,
    c: [u8; 5],
    x: u16, y: u16, x2: u16, y2: u16, x1: u16, y1: u16, mie: u16, st: u16, take: u16, obr: u16,
    inf1: u16, inf2: u16, inf3: u16, inf4: u16, inf5: u16, inf6: u16, funk: u16, anim: u16, inf7: u16,
    ox: u16, oy: u16, oox: u16, ooy: u16, cislo: u16,
    z1: u8, z2: u8,
    useanim: u8, change: u8, visible: u8, smer: u8,
    zas: [u8; 256],
}

// g_portal_t -- the level's [PRE] teleport record (siriel.h).
#[repr(C)]
#[derive(Copy, Clone)]
struct TPortal {
    f: c_uint, mie1: c_uint, x1: c_uint, y1: c_uint, x2: c_uint, y2: c_uint,
    mie2: c_uint, cx: c_uint, cy: c_uint, used: c_uint,
}

// g_lift_t -- the level's [LIFT] record (siriel.h).
#[repr(C)]
#[derive(Copy, Clone)]
struct TLift {
    f: c_uint, mie: c_uint, x1: c_uint, y1: c_uint, x2: c_uint, y2: c_uint,
    smer: c_uint, rychlost: c_uint, used: c_uint,
}

// t_stage -- the current level's room record (AKTIV35.PAS:64).  mie is
// array[0..38,0..26] but the first dim is MIE_X+2 (=40) so save_map()/load_map()
// can move the full 40-byte padded row.
#[repr(C)]
#[derive(Copy, Clone)]
struct TStage {
    meno: [u8; 20],
    obr: [u8; 12],
    mie: [[u8; 27]; 40],
    stav: u8,
}

// t_hraci -- a single hi-score entry (AKTIV35.PAS).
#[repr(C)]
#[derive(Copy, Clone)]
struct THraci {
    len: u8,
    buf: [u8; 12],
    score: c_int,
}

// t_level -- level record (siriel.h).
#[repr(C)]
#[derive(Copy, Clone)]
struct TLevel {
    meno: [u8; 30],
    subor: [u8; 12],
}

// t_levels -- the levely^ table (siriel.h).
#[repr(C)]
#[derive(Copy, Clone)]
struct TLevels {
    pocet: u16,
    lev: [TLevel; 19],
}

// t_diskx -- data_disks^[f] (siriel.h).  NOTE: DIFFERENT from datx.h's diskx
// (meno[25] vs meno[64]); this is the C-runtime copy indexed 1..19.
#[repr(C)]
#[derive(Copy, Clone)]
struct TDiskx {
    meno: [u8; 25],
    subor: [u8; 128],
    verzia: u16,
}

// datx.h diskx -- the scan_disks() output element (meno[64]).  Layout must
// match datx.c's `diskx` exactly, because load235 hands this array to the
// (now-Rust) scan_disks() which writes into it.
#[repr(C)]
#[derive(Copy, Clone)]
struct ScanDisk {
    meno: [c_char; 64],
    subor: [c_char; 128],
    verzia: c_ushort,
}

impl ScanDisk {
    const ZERO: ScanDisk = unsafe { core::mem::zeroed() };
}

// Every replica is all-zeroable -> a manual Default (via zeroed) is valid and
// matches the C global's zero-initialisation.  (#[derive(Default)] is
// unavailable for the >32 byte array fields on this toolchain.)
macro_rules! zeroed_default {
    ($t:ty) => {
        impl Default for $t {
            fn default() -> Self {
                unsafe { core::mem::zeroed() }
            }
        }
    };
}
zeroed_default!(TPredmet);
zeroed_default!(TPortal);
zeroed_default!(TLift);
zeroed_default!(TStage);
zeroed_default!(THraci);
zeroed_default!(TLevel);
zeroed_default!(TLevels);
zeroed_default!(TDiskx);

// Const ZERO values for the array globals below.  `#[derive(Default)]` is
// unavailable for the >32 byte array fields on this toolchain, and even the
// manual Default impl is not const, so we build the static initializers from
// these const `zeroed()` values instead (const `[ZERO; N]` repeat).
const DISK_ZERO: TDiskx = unsafe { core::mem::zeroed() };
const PORTAL_ZERO: TPortal = unsafe { core::mem::zeroed() };
const LIFT_ZERO: TLift = unsafe { core::mem::zeroed() };
const HRAC_ZERO: THraci = unsafe { core::mem::zeroed() };
const PREDMET_ZERO: TPredmet = unsafe { core::mem::zeroed() };
const STAGE_ZERO: TStage = unsafe { core::mem::zeroed() };
zeroed_default!(ScanDisk);

// ---------------------------------------------------------------------------
// C globals / bridge functions we read (unsafe FFI).
//
//   g_invisible / g_inusable / completer  -- defined in engine.c, read+written
//     by load_level_map() exactly like the C code (set_def defaults, then the
//     level's [INVISIBLE]/[FLOOR]/funk=9 door override them).
//   cc_set_start_pos                      -- engine.c (START option 3).
//   dat_load_array / scan_disks / subor_exist -- datx.c (now Rust), the DAT
//     reader the whole engine goes through.
// ---------------------------------------------------------------------------
extern "C" {
    static mut g_invisible: u8;
    static mut g_inusable: u8;
    static mut completer: c_int;
    fn cc_set_start_pos(x: c_ushort, y: c_ushort);
    fn dat_load_array(
        sub: *const c_char,
        kluc: *const c_char,
        buf: *mut u8,
        bufsz: c_int,
    ) -> c_int;
    fn scan_disks(pat: *const c_char, disks: *mut ScanDisk, max: c_int) -> c_int;
    fn subor_exist(s: *const c_char) -> c_int;
}

// Read / write a C-owned extern static by name (engine.c).  `addr_of!` gives a
// const ptr; `.cast::<u8>()` lets us write through it under unsafe.
macro_rules! cread {
    ($s:ident) => {
        unsafe { ptr::addr_of!($s).read() }
    };
}
macro_rules! cwrite {
    ($s:ident, $val:expr) => {
        unsafe { ptr::addr_of_mut!($s).cast::<u8>().write($val) };
    };
}

// ---------------------------------------------------------------------------
// Small C-string helpers.
// ---------------------------------------------------------------------------

// byte_at(b, i): like C `b[i]` where b is a NUL-terminated C string -- returns
// 0 one past the end (== the byte C reads at the NUL terminator).  The C loops
// in this file never index past that, so this reproduces C semantics exactly.
#[inline]
fn byte_at(b: &[u8], i: usize) -> u8 {
    b.get(i).copied().unwrap_or(0)
}

// strcmp(a, b) -> signed diff of the first differing byte (0 == equal).
fn c_strcmp(a: *const c_char, b: *const c_char) -> c_int {
    unsafe {
        let a = CStr::from_ptr(a).to_bytes();
        let b = CStr::from_ptr(b).to_bytes();
        for i in 0..a.len().min(b.len()) {
            if a[i] != b[i] {
                return a[i] as c_int - b[i] as c_int;
            }
        }
        a.len() as c_int - b.len() as c_int
    }
}

// strncpy(dst, src, n) then dst[n] = '\0' -- matches C strncpy (which copies
// exactly n bytes, NUL-padding when src is shorter) plus the trailing NUL the
// C callers always add explicitly.
fn c_strncpy(dst: *mut c_char, src: *const c_char, n: usize) {
    unsafe {
        let s = CStr::from_ptr(src).to_bytes();
        let dst = dst as *mut u8;
        for i in 0..n {
            ptr::addr_of_mut!(*dst).add(i).write(byte_at(s, i));
        }
        ptr::addr_of_mut!(*dst).add(n).write(0);
    }
}

// Copy a NUL-terminated C string into a fixed [u8; N] field exactly like
// `strncpy(field, src, N-1); field[N-1] = 0;` (used for the g_cfg string
// fields, which are &mut [u8] slices here).
fn c_field_copy(field: &mut [u8], src: *const c_char) {
    unsafe {
        let s = CStr::from_ptr(src).to_bytes();
        let n = s.len().min(field.len() - 1);
        field[..n].copy_from_slice(&s[..n]);
        for i in n..field.len() {
            field[i] = 0;
        }
    }
}

// cstr!("...") -> *const c_char to a NUL-terminated 'static byte string.
//
// IMPORTANT: we must NOT use `$s.as_ptr()` here. In this crate the compiler
// packs string literals contiguously in .rodata WITHOUT per-element NUL
// separators, so `CStr::from_ptr($s.as_ptr())` over-reads the keyword straight
// into the next literal (measured: "MENO" read as 1099 bytes). That made every
// option-branch `cstrcmp(nm, cstr!("MENO"))` return non-zero, so load_level_map
// never populated st.mie / st.meno. `concat!($s,"\0")` forces a private,
// properly NUL-terminated 'static for each keyword.
macro_rules! cstr {
    ($s:literal) => {{
        const _CS: &[u8] = concat!($s, "\0").as_bytes();
        _CS.as_ptr() as *const core::ffi::c_char
    }};
}

// ---------------------------------------------------------------------------
// M16(src, field) : mov_num into a predmet unsigned-short member.  mov_num
// parses into a 4-byte long, so it must go through a long temp -- passing the
// address of a 2-byte packed-struct member would write 2 overflow bytes into
// the next field.  (v)->field is then narrowed to u16.
// ---------------------------------------------------------------------------
macro_rules! m16 {
    ($src:expr, $v:expr, $field:ident) => {{
        let mut _lm: c_long = 0;
        unsafe { mov_num($src, &mut _lm, ptr::addr_of_mut!(count)) };
        ($v).$field = _lm as u16;
    }};
}

// ---------------------------------------------------------------------------
// val_word / val / mov_* -- the GEO.PAS token extractors (plain C strings).
// ---------------------------------------------------------------------------

// val_word: parse a (possibly prefixed) integer, return the error code (0 ==
// ok).  Ported line-by-line from load235.c.
fn val_word(s: *const c_char, code: *mut u16) -> u16 {
    unsafe {
        let b = CStr::from_ptr(s).to_bytes();
        let len = b.len() as u16;
        let mut val: u16 = 0;
        let mut i: u16 = 1;
        let mut neg = false;
        let mut base: u16 = 10;
        while i <= len && (byte_at(b, (i - 1) as usize) == b' ' || byte_at(b, (i - 1) as usize) == b'\t')
        {
            i += 1;
        }
        if i <= len {
            let c = byte_at(b, (i - 1) as usize);
            if c == b'-' {
                neg = true;
                i += 1;
            } else if c == b'+' {
                i += 1;
            }
        }
        if i <= len {
            match byte_at(b, (i - 1) as usize) {
                b'$' | b'X' | b'x' => {
                    base = 16;
                    i += 1;
                }
                b'%' => {
                    base = 2;
                    i += 1;
                }
                b'&' => {
                    base = 8;
                    i += 1;
                }
                b'0' => {
                    if i < len && (byte_at(b, i as usize) == b'x' || byte_at(b, i as usize) == b'X') {
                        i += 2;
                        base = 16;
                    }
                }
                _ => {}
            }
        }
        if i <= len {
            while i <= len && byte_at(b, (i - 1) as usize) == b'0' {
                i += 1;
            }
        }
        if neg || i > len {
            *code = i;
            return 0;
        }
        {
            let c = byte_at(b, (i - 1) as usize);
            if c == 0 {
                if i > 1 && byte_at(b, (i - 2) as usize) == b'0' {
                    *code = 0;
                } else {
                    *code = i;
                }
                return 0;
            }
        }
        let mut u_prev: u16 = 0;
        while i <= len {
            let cc = byte_at(b, (i - 1) as usize);
            let u: u16;
            if cc >= b'0' && cc <= b'9' {
                u = (cc - b'0') as u16;
            } else if cc >= b'A' && cc <= b'F' {
                u = (cc - b'A' + 10) as u16;
            } else if cc >= b'a' && cc <= b'f' {
                u = (cc - b'a' + 10) as u16;
            } else if cc == 0 {
                break;
            } else {
                u = 16;
            }
            u_prev = val;
            if u >= base || ((0xFFFFu16 - u) / base) < u_prev {
                val = 0;
                *code = i;
                return 0;
            }
            val = val * base + u;
            i += 1;
        }
        *code = 0;
        return val;
    }
}

#[no_mangle]
pub extern "C" fn val(s: *const c_char, out: *mut c_long) -> c_int {
    let mut code: u16 = 0;
    let v = val_word(s, &mut code) as c_long;
    unsafe {
        if !out.is_null() {
            ptr::addr_of_mut!(*out).write(v);
        }
    }
    code as c_int /* 0 on success, else the failing index */
}

#[no_mangle]
pub extern "C" fn mov_string(src: *const c_char, dst: *mut c_char, dstsz: c_int, poradie: *mut u16) {
    unsafe {
        let b = CStr::from_ptr(src).to_bytes();
        let len = b.len() as u16;
        let mut p = *poradie;
        let mut n: usize = 0;
        if len >= p {
            loop {
                let c = byte_at(b, (p as usize) - 1);
                if n < (dstsz as usize) - 1 {
                    ptr::addr_of_mut!(*dst).add(n).write(c as c_char);
                }
                n += 1;
                p += 1;
                if p > len {
                    break;
                }
                /* C checks the NEXT char (src[p-1] after the increment) for the
                   delimiter, NOT the one just written.  Matching that means the
                   delimiter is never copied into <dst> and poradie advances by 2
                   past the token (not 3).  The old Rust form copied the comma
                   into dst, which poisoned val_word() (e.g. "9," -> code=2). */
                let nx = byte_at(b, (p as usize) - 1);
                if nx == b'~' {
                    break;
                }
                if nx == b',' {
                    break;
                }
            }
            p += 1;
        }
        let nn = if n < (dstsz as usize) {
            n
        } else {
            (dstsz as usize) - 1
        };
        ptr::addr_of_mut!(*dst).add(nn).write(0);
        *poradie = p;
    }
}

fn mov_num(src: *const c_char, out: *mut c_long, poradie: *mut u16) {
    unsafe {
        let mut row = [0u8; 256];
        let mut code: u16 = 0;
        mov_string(src, row.as_mut_ptr() as *mut c_char, row.len() as c_int, poradie);
        if byte_at(&row, 0) == 0 {
            ptr::addr_of_mut!(*out).write(0);
        } else {
            ptr::addr_of_mut!(*out).write(val_word(row.as_ptr() as *const c_char, &mut code) as c_long);
        }
    }
}

fn mov_num2(src: *const c_char, out: *mut u8, poradie: *mut u16) {
    unsafe {
        let mut row = [0u8; 256];
        let mut code: u16 = 0;
        mov_string(src, row.as_mut_ptr() as *mut c_char, row.len() as c_int, poradie);
        if byte_at(&row, 0) == 0 {
            ptr::addr_of_mut!(*out).write(0);
        } else {
            ptr::addr_of_mut!(*out).write(val_word(row.as_ptr() as *const c_char, &mut code) as u8);
        }
    }
}

#[no_mangle]
pub extern "C" fn out_string(s: *mut c_char, _sz: c_int) -> *mut c_char {
    unsafe {
        let mut len: usize = 0;
        while ptr::addr_of!(*s).add(len).read() != 0 {
            len += 1;
        }
        if len > 0 {
            let mut raw: usize = 1;
            let mut d: usize = 0;
            while raw < len {
                ptr::addr_of_mut!(*s).add(d).write(ptr::addr_of!(*s).add(raw).read());
                d += 1;
                raw += 1;
            }
            ptr::addr_of_mut!(*s).add(d).write(0);
        }
        s
    }
}

#[no_mangle]
pub extern "C" fn upcased(s: *mut c_char) {
    unsafe {
        let mut p = s;
        while *p != 0 {
            let byte = *p as u8;
            if byte.is_ascii_lowercase() {
                *p = (byte - b'a' + b'A') as c_char;
            }
            p = p.add(1);
        }
    }
}

fn get_name_normal(src: *const c_char, dst: *mut c_char, dstsz: c_int) {
    unsafe {
        let b = CStr::from_ptr(src).to_bytes();
        let len = b.len();
        let mut chars = [0u8; 256];
        let mut fr: usize = 0;
        let mut n: usize = 0;
        if byte_at(b, 0) != b';' {
            loop {
                fr += 1;
                if byte_at(b, fr - 1) == b'[' {
                    break;
                }
                if fr > len {
                    break;
                }
            }
            fr += 1;
            loop {
                if n < chars.len() {
                    chars[n] = byte_at(b, fr - 1);
                }
                n += 1;
                fr += 1;
                if byte_at(b, fr - 1) == b']' {
                    break;
                }
                if fr > len {
                    break;
                }
            }
        }
        let dn = if n > (dstsz as usize) - 1 {
            (dstsz as usize) - 1
        } else {
            n
        };
        if dn > 0 {
            ptr::copy_nonoverlapping(chars.as_ptr(), dst as *mut u8, dn);
        }
        ptr::addr_of_mut!(*dst).add(dn).write(0 as c_char);
    }
}

fn get_funk_normal(src: *const c_char, dst: *mut c_char, dstsz: c_int) {
    unsafe {
        let b = CStr::from_ptr(src).to_bytes();
        let len = b.len();
        let mut chars = [0u8; 256];
        let mut fr: usize = 0;
        let mut n: usize = 0;
        if byte_at(b, 0) != b';' {
            loop {
                fr += 1;
                if byte_at(b, fr - 1) == b'=' {
                    break;
                }
                if fr > len {
                    break;
                }
            }
            fr += 1;
            while fr <= len {
                if n < chars.len() {
                    chars[n] = byte_at(b, fr - 1);
                }
                n += 1;
                fr += 1;
            }
        }
        let dn = if n > (dstsz as usize) - 1 {
            (dstsz as usize) - 1
        } else {
            n
        };
        if dn > 0 {
            ptr::copy_nonoverlapping(chars.as_ptr(), dst as *mut u8, dn);
        }
        ptr::addr_of_mut!(*dst).add(dn).write(0 as c_char);
    }
}

fn get_name(src: *const c_char, dst: *mut c_char, dstsz: c_int) {
    get_name_normal(src, dst, dstsz);
    upcased(dst);
}

fn get_funk(src: *const c_char, dst: *mut c_char, dstsz: c_int) {
    get_funk_normal(src, dst, dstsz);
    upcased(dst);
}

// check_lan : var ciel; zdroj.  Returns 0 (plain copy), 1 (tilde prefix, lang
// no match), 2 (tilde prefix, lang matched -> strips the ~LLL~ marker).  On
// tilde-no-match PASCAL leaves <ciel> UNCHANGED (this is load_level_list).
fn check_lan(dst: *mut c_char, src: *const c_char, dstsz: c_int) -> c_int {
    unsafe {
        let mut res: c_int = 0;
        let ja = cread!(g_ja);
        if byte_at(CStr::from_ptr(src).to_bytes(), 0) == b'~' {
            let sb = CStr::from_ptr(src).to_bytes();
            let mut s = [0u8; 8];
            let mut slen: usize = 0;
            let mut f: usize = 2;
            while f <= 4 {
                let c = byte_at(sb, f - 1);
                if c != 0 {
                    if slen < 7 {
                        s[slen] = c;
                        s[slen + 1] = 0;
                        slen += 1;
                    }
                }
                f += 1;
            }
            res = 1;
            if ja <= 2 && c_strcmp((*ptr::addr_of!(g_language))[ja as usize], s.as_ptr() as *const c_char) == 0 {
                res = 2;
                c_strncpy(dst, src, (dstsz - 1) as usize);
                let mut k: usize = 0;
                while k < 5 {
                    out_string(dst, dstsz);
                    k += 1;
                }
            }
        } else {
            c_strncpy(dst, src, (dstsz - 1) as usize);
            res = 0;
        }
        res
    }
}

// check_lan2 : like check_lan but on tilde-no-match it CLEARS ciel to '' (the
// [TEXT] / [VEC] handler path).
fn check_lan2(dst: *mut c_char, src: *const c_char, dstsz: c_int) -> c_int {
    unsafe {
        let mut res: c_int = 0;
        let ja = cread!(g_ja);
        if byte_at(CStr::from_ptr(src).to_bytes(), 0) == b'~' {
            let sb = CStr::from_ptr(src).to_bytes();
            let mut s = [0u8; 8];
            let mut slen: usize = 0;
            let mut f: usize = 2;
            while f <= 4 {
                let c = byte_at(sb, f - 1);
                if c != 0 {
                    if slen < 7 {
                        s[slen] = c;
                        s[slen + 1] = 0;
                        slen += 1;
                    }
                }
                f += 1;
            }
            res = 1;
            if ja <= 2 && c_strcmp((*ptr::addr_of!(g_language))[ja as usize], s.as_ptr() as *const c_char) == 0 {
                res = 2;
                c_strncpy(dst, src, (dstsz - 1) as usize);
                let mut k: usize = 0;
                while k < 5 {
                    out_string(dst, dstsz);
                    k += 1;
                }
            } else {
                ptr::addr_of_mut!(*dst).write(0);
            }
        } else {
            c_strncpy(dst, src, (dstsz - 1) as usize);
            res = 0;
        }
        res
    }
}

// defined(s): TRUE if s matches a CONFIG option keyword.  option[] is
// uppercase and the DAT keywords are uppercase too, so we compare the upcased
// keyword.
fn defined(s: *const c_char) -> c_int {
    unsafe {
        let b = CStr::from_ptr(s).to_bytes();
        let mut f: usize = 1;
        while f <= NUM_OPT {
            let opt = (*ptr::addr_of!(option))[f];
            if c_strcmp(opt, s) == 0 {
                return 1;
            }
            f += 1;
        }
        0
    }
}

// set_meno(v, s): vec^[l].meno := s  (string[5]: len@0, chars@1..5)
fn set_meno(v: *mut TPredmet, s: *const c_char) {
    unsafe {
        let b = CStr::from_ptr(s).to_bytes();
        let n = b.len().min(5);
        (*v).len = n as u8;
        ptr::copy_nonoverlapping(b.as_ptr(), (*v).c.as_mut_ptr(), n);
    }
}

// ===========================================================================
