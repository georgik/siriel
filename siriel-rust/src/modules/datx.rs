//! datx — port of `siriel-c/src/c/datx.c` (the Siriel 3.5 DAT resource
//! reader, a re-implementation of the Pascal unit BLOCKX.PAS).
//!
//! This is the DAT half of the build (next to `fb_shm.c`, the framebuffer
//! half). Every other module — `load235`, `game_menu`, `engine`, and the
//! `sound` port — reads blocks through `dat_load_array`; `engine` reads
//! palettes through `load_palette_block`; `load235` scans disks through
//! `scan_disks` / `subor_exist`. So `datx` is the *foundational* module: the
//! first one worth porting because it is a pure data reader with no engine
//! globals and no cross-module calls of its own.
//!
//! FAITHFULNESS CONTRACT
//!   * The C `datx.c` is the reference. This port must produce the SAME bytes
//!     for the SAME inputs: same block found, same Start/Size, same number of
//!     bytes loaded (and the same zero-fill of the caller's buffer), same
//!     directory-match results for `subor_exist` / `scan_disks`. A wrong port
//!     shows up as black frames (no palette) or a level that never loads.
//!
//! WHY IT IS EASY
//!   * Owns all of its state (file handles, in-stack buffers) — no flat engine
//!     globals are read or written.
//!   * No cross-module calls (the one `subor_exist`/`scan_disks` pair is
//!     internal to datx).
//!   * No FPC-mangled symbols, no threading, no platform I/O beyond POSIX
//!     file + directory access — all of which map straight onto `std::fs`.
//!
//! The only POSIX surface that has no `std` equivalent is `fnmatch()`
//! (the DOS `findfirst` pattern match used by `subor_exist` / `scan_disks`).
//! It is reimplemented here in pure `std` and is validated against the C
//! `fnmatch` in the test harness.
//!
//! WASM (browser) SUPPORT
//!   * `std::fs` does not exist on `wasm32-unknown-unknown` — every call
//!     panics at runtime ("not supported on wasm32-unknown-unknown"). The
//!     engine reads MAIN.DAT / SIRIEL35.DAT by relative name, so the browser
//!     variant cannot `read_dir(".")` / `File::open`. Instead:
//!       * `load_dat(name)` fetches the file from the server (relative to
//!         index.html) and caches it in a static map. The async prefetch in
//!         `src/window_macroquad.rs` populates the cache BEFORE `siriel_init`.
//!       * `list_dats()` returns the known DAT filenames on wasm (the engine
//!         only ever scans `*.dat` / `*.DAT`); on native it lists the cwd.
//!     The read path itself is identical on both targets: the bytes are wrapped
//!     in a `std::io::Cursor<Vec<u8>>` (a `DatFile`) so `find_block` /
//!     `load_array` / the low-level seek helpers work unchanged. This keeps the
//!     byte-for-byte faithfulness contract intact.

// Only silence lints when datx is still C (`rust_datx` off) — keep them live in
// the full-RUST parity build.
#![cfg_attr(not(rust_datx), allow(dead_code, unused_imports, unused_variables))]

use std::ffi::CStr;
#[cfg(not(target_arch = "wasm32"))]
use std::fs::File;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Write;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::os::raw::{c_char, c_int, c_ushort};
use std::ptr;

// DAT_CHUNK: the load-block chunk size (BLOCKX.loadchunksize).
const DAT_CHUNK: usize = 256;

// The Siriel DAT files the browser can fetch. `scan_disks` scans `*.dat` then
// `*.DAT`; fnmatch is case-sensitive so only the uppercase `.DAT` entries match
// the engine's `scan_disks("*.DAT", …)` call. Only SIRIEL35.DAT carries the
// SIRIEL35 version block, so it becomes the primary disk regardless of order.
#[cfg(target_arch = "wasm32")]
pub const DAT_FILES: [&str; 4] = ["MAIN.DAT", "SIRIEL35.DAT", "CAULDRON.DAT", "SCORE.DAT"];

// ---------------------------------------------------------------------------
// C-record replicas (must match the C layout byte-for-byte, hence #[repr(C)]).
// ---------------------------------------------------------------------------

// t_palette = record r,v,b : byte; end;  (packed, 3 B). Mirrors JxGRAf.
#[repr(C)]
#[derive(Copy, Clone, Default)]
struct TPalette {
    r: u8,
    v: u8,
    b: u8,
}

// diskx mirrors data_disks^[f] in SI35.PAS (meno/subor/verzia).
//   meno[64]  display name
//   subor[128] full 8.3 DAT filename
//   verzia    ver*100+ver*10+ver  (3-digit, from the SIRIEL35 block)
// Layout: 64 + 128 + 2 = 194, alignment 1 (no padding).
#[repr(C)]
#[derive(Copy, Clone)]
struct Diskx {
    meno: [c_char; 64],
    subor: [c_char; 128],
    verzia: c_ushort,
}

impl Default for Diskx {
    fn default() -> Self {
        Diskx {
            meno: [0; 64],
            subor: [0; 128],
            verzia: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// wasm DAT cache (browser only).
//
// The engine reads DAT files synchronously, but a browser can only get the
// bytes via an async `fetch`. So `src/window_macroquad.rs` prefetches every
// entry of `DAT_FILES` (awaiting each response + ArrayBuffer) BEFORE calling
// `siriel_init`, storing the bytes here. `load_dat` then returns them
// synchronously (cloning) — the read path is identical to the native disk read.
// ---------------------------------------------------------------------------

#[cfg(target_arch = "wasm32")]
static DAT_CACHE: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>,
> = std::sync::OnceLock::new();

#[cfg(target_arch = "wasm32")]
pub fn dat_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>> {
    DAT_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

// A seekable, in-memory view over a whole DAT file's bytes. `Cursor<Vec<u8>>`
// implements `Read` + `Seek`, so the block reader (find_block / load_array) and
// the low-level seek helpers are byte-for-byte identical on native + wasm.
type DatFile = Cursor<Vec<u8>>;

// Load a DAT file's full contents.
//   * native : read the file from disk (the engine runs from the data dir).
//   * wasm   : read from the pre-fetched cache (see DAT_CACHE above).
#[cfg(not(target_arch = "wasm32"))]
fn load_dat(name: &str) -> Option<Vec<u8>> {
    let mut v = Vec::new();
    let mut f = File::open(name).ok()?;
    f.read_to_end(&mut v).ok()?;
    Some(v)
}

#[cfg(target_arch = "wasm32")]
fn load_dat(name: &str) -> Option<Vec<u8>> {
    let cache = dat_cache();
    cache.lock().unwrap().get(name).cloned()
}

// Candidate filenames to scan.
//   * native : the current directory (mirrors the C `read_dir(".")`).
//   * wasm   : the known Siriel DAT set (there is no cwd on wasm32).
#[cfg(not(target_arch = "wasm32"))]
fn list_dats() -> Vec<String> {
    std::fs::read_dir(".")
        .ok()
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(target_arch = "wasm32")]
fn list_dats() -> Vec<String> {
    DAT_FILES.iter().map(|s| (*s).to_string()).collect()
}

// ---------------------------------------------------------------------------
// C-string helper.
// ---------------------------------------------------------------------------

// Convert a `*const c_char` to `&str` (None if NULL or not valid UTF-8).
fn c_str<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(p) }.to_str().ok()
}

// ---------------------------------------------------------------------------
// POSIX fnmatch (flags == 0), pure-std re-implementation.
//
// Returns true iff the WHOLE `string` matches `pattern`. Case-sensitive (the
// Siriel scans use BOTH "*.dat" and "*.DAT" precisely because matching is
// case-sensitive). Supports '?', '*' and '[...]' character classes with '^'/'!'
// negation and 'a-b' ranges. A malformed (unterminated) class matches nothing.
//
// This backs subor_exist()/scan_disks(), which are the DOS `findfirst` pattern
// match over the current directory. It is validated against the C fnmatch in
// the test harness.
// ---------------------------------------------------------------------------

fn fnmatch(pat: &[u8], string: &[u8]) -> bool {
    let (mut rp, mut sp) = (0usize, 0usize);
    // Backtrack point for the most recent '*'.
    let (mut star_rp, mut star_sp) = (usize::MAX, 0usize);

    while sp < string.len() {
        let backtrack = if rp < pat.len() {
            match pat[rp] {
                b'*' => {
                    star_rp = rp;
                    star_sp = sp;
                    rp += 1;
                    false
                }
                b'?' => {
                    rp += 1;
                    sp += 1;
                    false
                }
                b'[' => match char_class(&pat[rp..], string[sp]) {
                    Some((in_class, consumed)) => {
                        if in_class {
                            rp += consumed;
                            sp += 1;
                            false
                        } else {
                            return false;
                        }
                    }
                    None => return false,
                },
                c => {
                    if c != string[sp] {
                        true // mismatch -> try the '*' backtrack
                    } else {
                        rp += 1;
                        sp += 1;
                        false
                    }
                }
            }
        } else {
            true // pattern exhausted but string not
        };

        if backtrack {
            if star_rp != usize::MAX {
                rp = star_rp + 1;
                star_sp += 1;
                sp = star_sp;
            } else {
                return false;
            }
        }
    }

    // trailing '*'s consume the (now-exhausted) string.
    while rp < pat.len() && pat[rp] == b'*' {
        rp += 1;
    }
    rp == pat.len()
}

// `pat` starts AT the '['. Returns (in_class?, bytes consumed incl. brackets)
// or None if the class is unterminated / malformed.
fn char_class(pat: &[u8], c: u8) -> Option<(bool, usize)> {
    let mut i = 1usize; // skip '['
    let neg = i < pat.len() && (pat[i] == b'^' || pat[i] == b'!');
    if neg {
        i += 1;
    }
    let mut matched = false;

    // ']' right after '[' (or after '^'/'!') is a literal ']' char.
    if i < pat.len() && pat[i] == b']' {
        if c == b']' {
            matched = true;
        }
        i += 1;
    }

    while i < pat.len() && pat[i] != b']' {
        if pat[i] == b'-' && i >= 2 && i + 1 < pat.len() && pat[i + 1] != b']' {
            // range lo-hi : lo = char before '-', hi = char after '-'
            let lo = pat[i - 1];
            let hi = pat[i + 1];
            if c >= lo && c <= hi {
                matched = true;
            }
            i += 2;
        } else {
            if pat[i] == c {
                matched = true;
            }
            i += 1;
        }
    }

    if i < pat.len() && pat[i] == b']' {
        Some((matched != neg, i + 1))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Low-level file helpers (mirror the static helpers in datx.c).
//
// These take a `&mut DatFile` (a `Cursor<Vec<u8>>`) so the SAME code runs on
// native (bytes read from disk) and wasm (bytes fetched from the server).
// ---------------------------------------------------------------------------

// seek(off) + read exactly `buf` bytes. Returns false on any error.
fn read_exact_at(file: &mut DatFile, off: u64, buf: &mut [u8]) -> bool {
    if file.seek(SeekFrom::Start(off)).is_err() {
        return false;
    }
    file.read_exact(buf).is_ok()
}

// Read the 16-bit record count at offset 0 (little-endian WORD).
fn read_count(file: &mut DatFile) -> Option<u16> {
    let mut b = [0u8; 2];
    if !read_exact_at(file, 0, &mut b) {
        return None;
    }
    Some(u16::from_le_bytes(b))
}

// Read a 32-bit signed little-endian value at `off` (mirrors dat_read_int32).
fn read_int32_le(file: &mut DatFile, off: u64) -> Option<i32> {
    let mut b = [0u8; 4];
    if !read_exact_at(file, off, &mut b) {
        return None;
    }
    Some(i32::from_le_bytes(b))
}

// ---------------------------------------------------------------------------
// find_block: scan the records for a matching (already-built) 8-byte key.
// Mirrors the static `find_block` in datx.c. Returns (start, size) on hit.
// ---------------------------------------------------------------------------

fn find_block(sub: &str, key: &str) -> Option<(i64, i64)> {
    let mut file = match load_dat(sub).map(Cursor::new) {
        Some(f) => f,
        None => return None,
    };
    let nrec = match read_count(&mut file) {
        Some(n) => n,
        None => return None,
    };
    if nrec == 0 {
        return None;
    }

    // Build the #0-padded 8-byte TKey (mirrors the C k8[8]).
    let mut k8 = [0u8; 8];
    let kb = key.as_bytes();
    let n = kb.len().min(8);
    k8[..n].copy_from_slice(&kb[..n]);

    for i in 0..nrec {
        let off = 2 + (i as u64) * 16; // records start after the 2-byte count
        let mut rec = [0u8; 16];
        if !read_exact_at(&mut file, off, &mut rec) {
            break;
        }
        if &rec[0..8] == &k8 {
            let s = read_int32_le(&mut file, off + 8)? as i64;
            let z = read_int32_le(&mut file, off + 12)? as i64;
            return Some((s, z));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Internal, &str-based implementations of the public surface. The thin
// `#[no_mangle] extern "C"` wrappers below only convert raw pointers.
// ---------------------------------------------------------------------------

fn checkblock_header(sub: &str) -> bool {
    let mut file = match load_dat(sub).map(Cursor::new) {
        Some(f) => f,
        None => return false,
    };
    let mut b = [0u8; 2];
    read_exact_at(&mut file, 0, &mut b) && b[1] == 0 // 2nd byte must be NUL
}

fn checkblock_info(sub: &str, key: &str) -> bool {
    if !checkblock_header(sub) {
        return false;
    }
    find_block(sub, key).is_some()
}

fn block_size(sub: &str, key: &str) -> i64 {
    find_block(sub, key).map(|(_, z)| z).unwrap_or(0)
}

fn load_array(sub: &str, key: &str, buf: &mut [u8]) -> usize {
    // loadblock_array: zero-fill the whole destination first (the Pascal
    // array is zero-filled), so bytes past the block read as 0.
    for b in buf.iter_mut() {
        *b = 0;
    }

    // NULL guard + existence: a missing DAT (no data disk in cwd) must not be
    // passed to fnmatch. Returning 0 makes the caller take its "missing" path.
    if !subor_exist_inner(sub) {
        return 0;
    }
    if !subor_exist_inner(sub) {
        return 0;
    }
    let (start, size) = match find_block(sub, key) {
        Some(v) => v,
        None => {
            return 0;
        }
    };
    if size <= 0 || buf.len() < size as usize {
        return 0;
    }

    let mut file = match load_dat(sub).map(Cursor::new) {
        Some(f) => f,
        None => return 0,
    };
    if file.seek(SeekFrom::Start(start as u64)).is_err() {
        return 0;
    }
    let mut loaded: usize = 0;
    let mut remaining = size as usize;
    let mut chunk = [0u8; DAT_CHUNK];
    while remaining > 0 {
        let n = remaining.min(DAT_CHUNK);
        match file.read(&mut chunk[..n]) {
            Ok(0) => break,
            Ok(got) => {
                buf[loaded..loaded + got].copy_from_slice(&chunk[..got]);
                loaded += got;
                remaining -= got;
            }
            Err(_) => break,
        }
    }
    loaded
}

fn getblock_out(sub: &str, key: &str, ystup: &str) -> bool {
    let (start, size) = match find_block(sub, key) {
        Some(v) => v,
        None => return false,
    };
    if size <= 0 {
        return false;
    }
    // wasm has no filesystem writes and the engine never calls dat_getblock_out
    // (it is a text-dump utility used only by the C test bins); bail out.
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (start, size, ystup);
        return false;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut out = match File::create(ystup) {
            Ok(o) => o,
            Err(_) => return false,
        };
        let mut file = match load_dat(sub).map(Cursor::new) {
            Some(f) => f,
            None => return false,
        };
        if file.seek(SeekFrom::Start(start as u64)).is_err() {
            return false;
        }
        let mut remaining = size as usize;
        let mut buf = [0u8; 4096];
        while remaining > 0 {
            let n = remaining.min(buf.len());
            match file.read(&mut buf[..n]) {
                Ok(0) => break,
                Ok(got) => {
                    if out.write_all(&buf[..got]).is_err() {
                        break;
                    }
                    remaining -= got;
                }
                Err(_) => break,
            }
        }
        true
    }
}

fn palette_block(sub: &str, kluc: &str, palx: &mut [TPalette]) {
    // zero the whole palette (mirror the C memset before the load)
    for p in palx.iter_mut() {
        *p = TPalette::default();
    }

    // strip a leading '>' (BLOCKX.out_string)
    let key = if let Some(rest) = kluc.strip_prefix('>') {
        rest
    } else {
        kluc
    };

    let mut buf = [0u8; 768];
    if load_array(sub, key, &mut buf) < 768 {
        return; // not found / short -> leave black
    }

    // 768 bytes -> 256 triplets, read in order r,v,b (verbatim 8-bit).
    for f in 0..768 {
        let idx = f / 3;
        match f % 3 {
            0 => palx[idx].r = buf[f],
            1 => palx[idx].v = buf[f],
            _ => palx[idx].b = buf[f],
        }
    }
}

// subor_exist_inner: DOS findfirst pattern match over the current directory.
fn subor_exist_inner(pat: &str) -> bool {
    if pat.is_empty() {
        return false;
    }
    // Native: list the cwd. wasm: the known DAT set (see list_dats).
    for name in list_dats() {
        if name.starts_with('.') {
            continue;
        }
        if fnmatch(pat.as_bytes(), name.as_bytes()) {
            return true;
        }
    }
    false
}

fn scan_disks_inner(pat: &str, disks: &mut [Diskx]) -> usize {
    let mut n = 0usize;
    // Native: list the cwd. wasm: the known DAT set (see list_dats).
    for name in list_dats() {
        if name.starts_with('.') {
            continue;
        }
        let m = fnmatch(pat.as_bytes(), name.as_bytes());
        if !m {
            continue;
        }
        if name.len() >= 256 {
            continue; // strlen(name) >= sizeof(name[256])
        }
        // dup guard: same subor already recorded
        let dup = (0..n).any(|g| disk_subor_eq(&disks[g], &name));
        if dup {
            continue;
        }
        // SIRIEL35 block must be present
        if !checkblock_info(&name, "SIRIEL35") {
            continue;
        }
        if n >= disks.len() {
            break;
        }
        // version from the SIRIEL35 block (3 ASCII digits)
        let mut verzia = 0u16;
        if let Some((start, size)) = find_block(&name, "SIRIEL35") {
            if size >= 3 {
                if let Some(mut f) = load_dat(&name).map(Cursor::new) {
                    let mut blk = [0u8; 3];
                    if read_exact_at(&mut f, start as u64, &mut blk) {
                        verzia = (blk[0].wrapping_sub(48) as u16) * 100
                            + (blk[1].wrapping_sub(48) as u16) * 10
                            + (blk[2].wrapping_sub(48) as u16);
                    }
                }
            }
        }
        // subor := name  (strncpy(dst, name, 127) + NUL-pad to 128)
        let bytes = name.as_bytes();
        let k = bytes.len().min(127);
        unsafe {
            let ptr = disks[n].subor.as_mut_ptr() as *mut u8;
            ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, k);
            ptr::write_bytes(ptr.add(k), 0, 128 - k);
            // meno := ''
            ptr::write_bytes(disks[n].meno.as_mut_ptr() as *mut u8, 0, 64);
        }
        disks[n].verzia = verzia;
        n += 1;
    }
    n
}

// Compare a disk's stored subor C string against `name`.
fn disk_subor_eq(d: &Diskx, name: &str) -> bool {
    let s = unsafe { CStr::from_ptr(d.subor.as_ptr()) }
        .to_str()
        .unwrap_or("");
    s == name
}

// ---------------------------------------------------------------------------
// Exported surface (datx.h) — identical C ABI to the C engine expects.
// Guarded by cfg(rust_datx): when datx is still C, these are absent and the C
// ref lib provides the symbols instead.
// ---------------------------------------------------------------------------

#[cfg(rust_datx)]
#[no_mangle]
pub extern "C" fn dat_open(sub: *const c_char) -> c_int {
    let sub = match c_str(sub) {
        Some(s) => s,
        None => return 0,
    };
    let mut file = match load_dat(sub).map(Cursor::new) {
        Some(f) => f,
        None => return 0,
    };
    (read_count(&mut file).unwrap_or(0) != 0) as c_int
}

#[cfg(rust_datx)]
#[no_mangle]
pub extern "C" fn dat_checkblock_header(filename: *const c_char) -> c_int {
    let filename = match c_str(filename) {
        Some(s) => s,
        None => return 0,
    };
    checkblock_header(filename) as c_int
}

#[cfg(rust_datx)]
#[no_mangle]
pub extern "C" fn dat_checkblock_info(sub: *const c_char, key: *const c_char) -> c_int {
    let sub = match c_str(sub) {
        Some(s) => s,
        None => return 0,
    };
    let key = match c_str(key) {
        Some(s) => s,
        None => return 0,
    };
    checkblock_info(sub, key) as c_int
}

#[cfg(rust_datx)]
#[no_mangle]
pub extern "C" fn dat_block_size(sub: *const c_char, key: *const c_char) -> c_int {
    let sub = match c_str(sub) {
        Some(s) => s,
        None => return 0,
    };
    let key = match c_str(key) {
        Some(s) => s,
        None => return 0,
    };
    block_size(sub, key) as c_int
}

#[cfg(rust_datx)]
#[no_mangle]
pub extern "C" fn dat_load_array(
    sub: *const c_char,
    kluc: *const c_char,
    buf: *mut u8,
    bufsz: c_int,
) -> c_int {
    let buf = unsafe { std::slice::from_raw_parts_mut(buf, bufsz.max(0) as usize) };
    let sub_s = c_str(sub);
    let sub = match sub_s {
        Some(s) => s,
        None => return 0,
    };
    let kluc = match c_str(kluc) {
        Some(s) => s,
        None => return 0,
    };
    load_array(sub, kluc, buf) as c_int
}

#[cfg(rust_datx)]
#[no_mangle]
pub extern "C" fn dat_getblock_out(
    sub: *const c_char,
    kluc: *const c_char,
    ystup: *const c_char,
) -> c_int {
    let sub = match c_str(sub) {
        Some(s) => s,
        None => return 0,
    };
    let kluc = match c_str(kluc) {
        Some(s) => s,
        None => return 0,
    };
    let ystup = match c_str(ystup) {
        Some(s) => s,
        None => return 0,
    };
    getblock_out(sub, kluc, ystup) as c_int
}

#[cfg(rust_datx)]
#[no_mangle]
pub extern "C" fn load_palette_block(sub: *const c_char, kluc: *const c_char, palx: *mut TPalette) {
    let palx = unsafe { std::slice::from_raw_parts_mut(palx, 256) };
    let sub = match c_str(sub) {
        Some(s) => s,
        None => return,
    };
    let kluc = match c_str(kluc) {
        Some(s) => s,
        None => return,
    };
    palette_block(sub, kluc, palx);
}

#[cfg(rust_datx)]
#[no_mangle]
pub extern "C" fn subor_exist(sub: *const c_char) -> c_int {
    let sub = match c_str(sub) {
        Some(s) => s,
        None => return 0,
    };
    subor_exist_inner(sub) as c_int
}

#[cfg(rust_datx)]
#[no_mangle]
pub extern "C" fn subor_crc(name: *const c_char) -> c_int {
    let name = match c_str(name) {
        Some(s) => s,
        None => return 2,
    };
    if subor_exist_inner(name) {
        0
    } else {
        2
    }
}

#[cfg(rust_datx)]
#[no_mangle]
pub extern "C" fn scan_disks(pat: *const c_char, disks: *mut Diskx, max: c_int) -> c_int {
    let pat = match c_str(pat) {
        Some(s) => s,
        None => return 0,
    };
    let disks = unsafe { std::slice::from_raw_parts_mut(disks, max.max(0) as usize) };
    scan_disks_inner(pat, disks) as c_int
}
