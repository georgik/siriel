//! flash_dat — serves the engine's DAT files from a dedicated flash DATA
//! partition, copied into PSRAM once at boot.
//!
//! The engine's DAT read path (`datx.rs`) wraps a whole DAT's bytes in a
//! `Cursor` and block-reads from it (`find_block` / `load_array`). On wasm the
//! bytes are prefetched into `DAT_CACHE`; on embedded there is no filesystem
//! and no `fetch`.
//!
//! Historically the first-data-disk DATs were baked into the app image with
//! `include_bytes!` (XIP `.rodata`). That made every firmware iteration
//! re-flash ~1.1 MB of game data. They now live in a separate raw `data`
//! partition (ESP32-S31 Korvo-1: flash `0x400000`, 2 MB — see espbrew's
//! `DefaultPartitionTable`), flashed ONCE with `espbrew flash --data ...`.
//! Firmware iterations re-flash only the (now small) app image; the data
//! partition is untouched because the app blob's erase extent stops well
//! before `0x400000`.
//!
//! The data partition is NOT cache-MMU mapped by the 2nd-stage bootloader (it
//! maps only the app's DROM/IROM segments — see esp-idf
//! `bootloader_utility.c: set_cache_and_start_app`), so it cannot be read XIP.
//! Instead `init()` streams it over SPI with `esp_hal::flash::Flash::read`
//! (a `#[ram]` ROM wrapper, so the cache-suspend it performs is safe for XIP
//! code) through a small DRAM staging buffer and lands each DAT in PSRAM,
//! where `dat_bytes` serves it. This mirrors the wasm `DAT_CACHE` model exactly
//! — only the byte *source* differs (a PSRAM copy of the data partition
//! instead of a fetched `Vec<u8>`).
//!
//! DAT set (project decision 2026-12-09): the first data disk =
//! `MAIN.DAT` + `SIRIEL35.DAT`. `SIRIEL35.DAT` is the primary disk — it
//! carries the `SIRIEL35` version block that `scan_disks` keys on, so it is
//! the one that makes a disk "present".

use alloc::boxed::Box;
use alloc::vec;

use esp_hal::Blocking;
use esp_hal::flash::{Error as FlashError, Flash};
use esp_println::println;

/// Flash offset of the raw `data` partition. Must match espbrew's
/// `DataPartitionOffset` (internal/flash/espfmt) and the partition-table entry.
const DATA_PARTITION_OFFSET: u32 = 0x400000;

/// `MAIN.DAT` lives at partition+0x0 (flash 0x400000). Its slot is 256 KB —
/// the file is ~15 KB, so this leaves generous room to grow.
const MAIN_DAT_OFFSET: u32 = DATA_PARTITION_OFFSET + 0x000000;
const MAIN_DAT_SLOT: usize = 0x00040000;

/// `SIRIEL35.DAT` lives at partition+0x40000 (flash 0x440000). Its slot is
/// 1.75 MB — the file is ~1.07 MB. The two slots exactly tile the 2 MB
/// partition (0x40000 + 0x1C0000 == 0x200000).
const SIRIEL35_DAT_OFFSET: u32 = DATA_PARTITION_OFFSET + 0x040000;
const SIRIEL35_DAT_SLOT: usize = 0x001C0000;

/// The DAT set (the first data disk). Mirrors datx's `DAT_FILES` scan list,
/// restricted to what the data partition carries.
pub const BAKED_DATS: [&str; 2] = ["MAIN.DAT", "SIRIEL35.DAT"];

// PSRAM-resident DAT images, filled by `init`. The pointers are written once at
// boot (single-threaded, before the render loop and before any DAT access) and
// only read afterwards, so the unsynchronized static access is safe in
// practice. `null` means "init has not run / the partition is absent".
static mut MAIN_DAT_PTR: *const u8 = core::ptr::null();
static mut MAIN_DAT_LEN: usize = 0;
static mut SIRIEL35_DAT_PTR: *const u8 = core::ptr::null();
static mut SIRIEL35_DAT_LEN: usize = 0;

/// 4 KB DRAM staging buffer. `Flash::read` requires its destination buffer in
/// internal DRAM (PSRAM is rejected by esp-hal's `check_buffer`), so each flash
/// chunk is read here and then copied to its PSRAM home. A plain static lands
/// in `.bss` (internal RAM), not the `.siriel.bss` PSRAM section.
static mut STAGING: [u32; 1024] = [0; 1024];

/// Copy the DATs from the flash data partition into PSRAM and publish the
/// pointers `dat_bytes` serves. Call once at boot, AFTER the PSRAM heap is up
/// (the destination buffers are heap-allocated) and BEFORE any DAT access.
pub fn init(flash: &mut Flash<'_, Blocking>) -> Result<(), FlashError> {
    // Leak the buffers so they outlive this function as 'static; the PSRAM heap
    // owns them for the lifetime of the process.
    let main_buf: &'static mut [u8] = Box::leak(vec![0u8; MAIN_DAT_SLOT].into_boxed_slice());
    let siriel_buf: &'static mut [u8] = Box::leak(vec![0u8; SIRIEL35_DAT_SLOT].into_boxed_slice());

    copy_flash_region(flash, MAIN_DAT_OFFSET, main_buf)?;
    copy_flash_region(flash, SIRIEL35_DAT_OFFSET, siriel_buf)?;

    // Diagnostic: log first few bytes to verify data integrity
    if main_buf.len() >= 4 {
        let first_bytes = &main_buf[0..4];
        println!(
            "flash_dat: MAIN.DAT first 4 bytes: {:02x} {:02x} {:02x} {:02x}",
            first_bytes[0], first_bytes[1], first_bytes[2], first_bytes[3]
        );
    }
    if siriel_buf.len() >= 4 {
        let first_bytes = &siriel_buf[0..4];
        println!(
            "flash_dat: SIRIEL35.DAT first 4 bytes: {:02x} {:02x} {:02x} {:02x}",
            first_bytes[0], first_bytes[1], first_bytes[2], first_bytes[3]
        );
    }

    unsafe {
        MAIN_DAT_PTR = main_buf.as_ptr();
        MAIN_DAT_LEN = main_buf.len();
        SIRIEL35_DAT_PTR = siriel_buf.as_ptr();
        SIRIEL35_DAT_LEN = siriel_buf.len();
    }
    Ok(())
}

/// Read `dst.len()` bytes from flash at `flash_offset` into `dst`, in 4 KB
/// chunks staged through the DRAM buffer. Both DAT slots are exact multiples of
/// 4 KB, so every chunk is a full 1024-word read.
fn copy_flash_region(
    flash: &mut Flash<'_, Blocking>,
    flash_offset: u32,
    dst: &mut [u8],
) -> Result<(), FlashError> {
    const CHUNK: usize = 4096;
    let mut off = 0usize;
    while off < dst.len() {
        let n = CHUNK.min(dst.len() - off);
        let n_words = (n + 3) / 4;
        // Single-threaded boot-time use; no other reference to STAGING exists.
        let staging: &mut [u32] = unsafe { &mut STAGING[..n_words] };
        flash.read(flash_offset + off as u32, staging)?;
        let src: &[u8] =
            unsafe { core::slice::from_raw_parts(staging.as_ptr() as *const u8, n_words * 4) };
        dst[off..off + n].copy_from_slice(&src[..n]);
        off += n;
    }
    Ok(())
}

/// Look up a DAT by name (exact, uppercase — the engine scans `*.DAT`).
/// Returns the PSRAM-resident image once `init` has run, or `None` before then
/// / for an unknown name.
pub fn dat_bytes(name: &str) -> Option<&'static [u8]> {
    unsafe {
        match name {
            "MAIN.DAT" => {
                if MAIN_DAT_PTR.is_null() {
                    None
                } else {
                    Some(core::slice::from_raw_parts(MAIN_DAT_PTR, MAIN_DAT_LEN))
                }
            }
            "SIRIEL35.DAT" => {
                if SIRIEL35_DAT_PTR.is_null() {
                    None
                } else {
                    Some(core::slice::from_raw_parts(
                        SIRIEL35_DAT_PTR,
                        SIRIEL35_DAT_LEN,
                    ))
                }
            }
            _ => None,
        }
    }
}

/// Read the 16-bit record count at offset 0 (mirrors `datx::read_count`).
fn record_count(dat: &[u8]) -> Option<u16> {
    if dat.len() < 2 {
        return None;
    }
    Some(u16::from_le_bytes([dat[0], dat[1]]))
}

/// Locate an 8-byte-padded block key; returns `(start, size)`.
///
/// Mirrors `datx::find_block` byte-for-byte: a 2-byte record count, then
/// 16-byte records of `8-byte key + i32 LE start + i32 LE size`.
pub fn find_block(dat: &[u8], key: &str) -> Option<(i64, i64)> {
    let nrec = record_count(dat)?;

    // Build the #0-padded 8-byte TKey (mirrors the C k8[8]).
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

/// Read a block's bytes into `buf` (mirrors `datx::load_array`'s core read).
/// Returns the number of bytes read (0 on miss / buffer too small / OOB).
pub fn load_block(dat: &[u8], key: &str, buf: &mut [u8]) -> usize {
    let (start, size) = match find_block(dat, key) {
        Some(v) => v,
        None => return 0,
    };
    if size <= 0 || buf.len() < size as usize {
        return 0;
    }
    let start = start as usize;
    let size = size as usize;
    if start + size > dat.len() {
        return 0;
    }
    buf[..size].copy_from_slice(&dat[start..start + size]);
    size
}
