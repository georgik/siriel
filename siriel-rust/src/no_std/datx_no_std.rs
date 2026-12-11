//! datx_no_std — the no_std DAT seam: provides the `datx` externs load235
//! declares (`dat_load_array` / `scan_disks` / `subor_exist`) plus
//! `cc_set_start_pos`, backed by DAT byte blobs REGISTERED at boot.
//!
//! On desktop/wasm the DAT reader is `datx.rs` (file / fetch / DAT_CACHE
//! backends). The embedded app has no filesystem: `flash_dat::init` copies
//! MAIN.DAT + SIRIEL35.DAT from the flash data partition into PSRAM, and the
//! embedded boot registers those PSRAM slices here:
//!
//! ```ignore
//! datx_no_std::register_dat("MAIN.DAT", flash_dat::dat_bytes("MAIN.DAT").unwrap());
//! datx_no_std::register_dat("SIRIEL35.DAT", flash_dat::dat_bytes("SIRIEL35.DAT").unwrap());
//! ```
//!
//! After that the SHARED load235 level-list path works unchanged:
//! `load_level_list("SIRIEL35.DAT")` reads the CONFIG block through
//! `dat_load_array` exactly like the desktop engine.
//!
//! DAT block format (mirrors flash_dat.rs / datx.rs / BLOCKX.PAS):
//!   +0x00  u16 LE record count
//!   +0x02  per record (16 B): 8-byte #0-padded key + i32 LE start + i32 LE size
//!
//! KEEP-IN-SYNC: find_block/load_block mirror flash_dat.rs's copies byte-for-
//! byte; a format change must land in both (and datx.rs on desktop).

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int};
use core::ptr;

/// Maximum registered DATs (the Korvo-1 data partition carries two).
const MAX_DATS: usize = 8;

static mut DAT_NAMES: [*const u8; MAX_DATS] = [ptr::null(); MAX_DATS];
static mut DAT_NAME_LENS: [usize; MAX_DATS] = [0; MAX_DATS];
static mut DAT_PTRS: [*const u8; MAX_DATS] = [ptr::null(); MAX_DATS];
static mut DAT_LENS: [usize; MAX_DATS] = [0; MAX_DATS];
static mut DAT_COUNT: usize = 0;

/// Register a DAT byte blob under `name` (exact, uppercase — the engine scans
/// `*.DAT`). Call once at boot BEFORE any load235 call. Re-registering the
/// same name replaces the entry.
pub fn register_dat(name: &'static str, bytes: &'static [u8]) {
    unsafe {
        let n = DAT_COUNT;
        // Replace-in-place if the name is already registered.
        for i in 0..n {
            let old = core::slice::from_raw_parts(DAT_NAMES[i], DAT_NAME_LENS[i]);
            if old == name.as_bytes() {
                DAT_PTRS[i] = bytes.as_ptr();
                DAT_LENS[i] = bytes.len();
                return;
            }
        }
        if n >= MAX_DATS {
            return; // registry full — drop silently (boot log shows the miss)
        }
        DAT_NAMES[n] = name.as_ptr();
        DAT_NAME_LENS[n] = name.len();
        DAT_PTRS[n] = bytes.as_ptr();
        DAT_LENS[n] = bytes.len();
        DAT_COUNT = n + 1;
    }
}

/// Look up a registered DAT by exact name.
pub fn dat_bytes(name: &str) -> Option<&'static [u8]> {
    unsafe {
        for i in 0..DAT_COUNT {
            let old = core::slice::from_raw_parts(DAT_NAMES[i], DAT_NAME_LENS[i]);
            if old == name.as_bytes() {
                return Some(core::slice::from_raw_parts(DAT_PTRS[i], DAT_LENS[i]));
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------
// DAT block index (mirrors flash_dat.rs find_block / load_block)
// ---------------------------------------------------------------------------

fn record_count(dat: &[u8]) -> Option<u16> {
    if dat.len() < 2 {
        return None;
    }
    Some(u16::from_le_bytes([dat[0], dat[1]]))
}

/// Locate an 8-byte-padded block key; returns `(start, size)`.
pub fn find_block(dat: &[u8], key: &str) -> Option<(i64, i64)> {
    let nrec = record_count(dat)?;
    let mut k8 = [0u8; 8];
    let kb = key.as_bytes();
    let n = kb.len().min(8);
    k8[..n].copy_from_slice(&kb[..n]);
    for i in 0..nrec {
        let off = 2 + (i as usize) * 16;
        if off + 16 > dat.len() {
            break;
        }
        if dat[off..off + 8] == k8 {
            let start =
                i32::from_le_bytes([dat[off + 8], dat[off + 9], dat[off + 10], dat[off + 11]])
                    as i64;
            let size =
                i32::from_le_bytes([dat[off + 12], dat[off + 13], dat[off + 14], dat[off + 15]])
                    as i64;
            return Some((start, size));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// The externs load235 declares (extern "C" block in load235_p1.rs)
// ---------------------------------------------------------------------------

unsafe fn c_str(s: *const c_char) -> Option<Vec<u8>> {
    if s.is_null() {
        return None;
    }
    let mut v = Vec::new();
    let mut i = 0usize;
    loop {
        let b = unsafe { *s.add(i) };
        if b == 0 {
            return Some(v);
        }
        v.push(b as u8);
        i += 1;
        if i > 256 {
            return None; // runaway guard
        }
    }
}

/// dat_load_array(sub, kluc, buf, bufsz): load block `kluc` from DAT `sub`
/// into `buf` (at most `bufsz` bytes). Returns the number of bytes copied,
/// or <= 0 on miss (mirrors datx.rs's contract: load_level_list bails on <=0).
#[no_mangle]
pub unsafe extern "C" fn dat_load_array(
    sub: *const c_char,
    kluc: *const c_char,
    buf: *mut u8,
    bufsz: c_int,
) -> c_int {
    let sub_s = match unsafe { c_str(sub) } {
        Some(s) => s,
        None => return 0,
    };
    let kluc_s = match unsafe { c_str(kluc) } {
        Some(s) => s,
        None => return 0,
    };
    let sub_name = String::from_utf8_lossy(&sub_s);
    let key = String::from_utf8_lossy(&kluc_s);
    let dat = match dat_bytes(&sub_name) {
        Some(d) => d,
        None => return 0,
    };
    let (start, size) = match find_block(dat, &key) {
        Some(v) => v,
        None => return 0,
    };
    if size <= 0 || bufsz <= 0 {
        return 0;
    }
    let start = start as usize;
    let size = size as usize;
    if start + size > dat.len() {
        return 0;
    }
    let n = size.min(bufsz as usize);
    unsafe {
        ptr::copy_nonoverlapping(dat[start..start + n].as_ptr(), buf, n);
    }
    n as c_int
}

/// scan_disks(pat, disks, max): the embedded "directory" is the registered
/// DAT set. Match registered names against the glob `pat` (only the simple
/// `*.ext` form load235 uses: "*.dat" / "*.DAT"). Fills the caller's ScanDisk
/// array (meno[64] / subor[128] / verzia u16 — layout per load235_p1.rs) and
/// returns the count. `verzia` stays 0: the embedded data partition carries
/// exactly the version-matched DATs (the version block is checked by
/// flash_dat's self-test instead).
#[no_mangle]
pub unsafe extern "C" fn scan_disks(pat: *const c_char, disks: *mut u8, max: c_int) -> c_int {
    let pat_s = match unsafe { c_str(pat) } {
        Some(s) => s,
        None => return 0,
    };
    let pat = String::from_utf8_lossy(&pat_s);
    // Only the "*.ext" glob is supported (the two forms load_basic_config uses).
    let ext = match pat.strip_prefix("*.") {
        Some(e) => e.to_uppercase(),
        None => return 0,
    };
    let mut n = 0usize;
    let max = max as usize;
    unsafe {
        for i in 0..DAT_COUNT {
            if n >= max {
                break;
            }
            let name = core::slice::from_raw_parts(DAT_NAMES[i], DAT_NAME_LENS[i]);
            let name = String::from_utf8_lossy(name).to_uppercase();
            if !name.ends_with(&ext) {
                continue;
            }
            // ScanDisk layout (load235_p1.rs): meno[64] + subor[128] + verzia u16
            // = 194 bytes, all-zero default.
            let rec = disks.add(n * 194);
            ptr::write_bytes(rec, 0, 194);
            ptr::copy_nonoverlapping(
                name.as_ptr() as *const c_char,
                rec as *mut c_char,
                name.len().min(63),
            );
            ptr::copy_nonoverlapping(
                name.as_ptr() as *const c_char,
                rec.add(64) as *mut c_char,
                name.len().min(127),
            );
            n += 1;
        }
    }
    n as c_int
}

/// subor_exist(s): is a DAT with this name registered?
#[no_mangle]
pub unsafe extern "C" fn subor_exist(s: *const c_char) -> c_int {
    let s_s = match unsafe { c_str(s) } {
        Some(s) => s,
        None => return 0,
    };
    let name = String::from_utf8_lossy(&s_s);
    if dat_bytes(&name).is_some() {
        1
    } else {
        0
    }
}

// NOTE: cc_set_start_pos is NOT provided here — engine_cc.rs (now in the
// no_std tree) defines the real #[no_mangle] port, and load235's
// extern declaration resolves to it.

/// dat_block_size(sub, kluc): byte size of block `kluc` in DAT `sub` (0 when
/// missing).  engine_cc's cc_draw_gif_block_dat probes this before calling
/// dat_load_array (the GLIST/TEXTURA/etc. decode path).
#[no_mangle]
pub unsafe extern "C" fn dat_block_size(sub: *const c_char, kluc: *const c_char) -> c_int {
    let sub_s = match unsafe { c_str(sub) } {
        Some(s) => s,
        None => return 0,
    };
    let kluc_s = match unsafe { c_str(kluc) } {
        Some(s) => s,
        None => return 0,
    };
    let sub_name = String::from_utf8_lossy(&sub_s);
    let key = String::from_utf8_lossy(&kluc_s);
    match dat_bytes(&sub_name).and_then(|dat| find_block(dat, &key)) {
        Some((_start, size)) => size as c_int,
        None => 0,
    }
}
