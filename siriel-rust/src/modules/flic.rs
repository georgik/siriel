//! flic — port of `siriel-c/src/c/flic.c` (a step-able FLI/FLC decoder).
//!
//! A FLIC file is a 128-byte header followed by a chain of FRAME_TYPE chunks.
//! For a plain FLI (type 0xAF11) the first frame begins right after the header
//! (offset 128); the offset to the next frame is the end of the current frame
//! chunk, so we walk the file sequentially.
//!
//! Each FRAME_TYPE chunk (16-byte header) holds a list of subchunks; each
//! subchunk is a 6-byte header (size: DWORD LE, type: WORD LE) followed by
//! type-specific data.  Chunk sizes are padded up to an even number of bytes.
//! We decode the frame into an 8-bit w*h buffer, applying the palette
//! (COLOR_256/COLOR_64), then one of BYTE_RUN / DELTA_FLI / BLACK / FLI_COPY
//! for the pixel image.
//!
//! FAITHFULNESS CONTRACT
//!   * The C `flic.c` is the reference. This port must produce the SAME decoded
//!     bytes for the SAME FLI block: same palette (with COLOR_64 6-bit values
//!     scaled <<2), same frame image, same frame count, same `done` timing. A
//!     wrong port shows up as a garbled / half-drawn intro animation.
//!
//! WHY IT IS EASY
//!   * Owns all of its state in `flic_player_t` (`buf`/`prev`/`pal`). No flat
//!     engine globals are read or written. No cross-module calls. No FPC mangles.
//!   * The C engine OWNS the `flic_player_t` struct and hands `menu.c` /
//!     `engine.c` a pointer to it, so the Rust `FlicPlayer` replica must match
//!     the C layout **byte-for-byte** (`#[repr(C)]`, same field order/types).
//!
//! The decode helpers (`decode_palette`, `decode_brun`, `decode_delta_line`,
//! `decode_delta`, `flic_decode_frame`, `flic_count_frames`) mirror the C
//! statics exactly.  The thin `#[no_mangle] extern "C"` wrappers below only
//! convert the raw `flic_player_t *` the C caller passes in.

#![allow(dead_code)] // when flic is still C (rust_flic off) these are unused

use core::ffi::c_int;
use core::ptr;
// Raw allocator entry points. On desktop this is `std::alloc`; under no_std
// (the ESP32-S3 proof build) the same fns come from the `alloc` crate (the
// proof bin links `extern crate alloc`). `Layout` lives in `core::alloc` on
// both, so it stays an unconditional `core::alloc::Layout` path.
#[cfg(feature = "no_std")]
use alloc::alloc::{alloc_zeroed, dealloc};
#[cfg(not(feature = "no_std"))]
use std::alloc::{alloc_zeroed, dealloc};

// ---------------------------------------------------------------------------
// C-record replicas (must match the C layout byte-for-byte, hence #[repr(C)]).
// ---------------------------------------------------------------------------

// t_palette = record r,v,b : byte; end;  (packed, 3 B). Mirrors JxGRAf / flic.h.
#[repr(C)]
#[derive(Copy, Clone, Default)]
struct TPalette {
    r: u8,
    v: u8,
    b: u8,
}

// flic_player_t — the C engine allocates this and passes a pointer in, so the
// layout must match flic.h exactly (pointer fields sit at fixed offsets).
#[repr(C)]
struct FlicPlayer {
    data: *const u8,
    size: c_int,
    width: c_int,
    height: c_int,
    depth: c_int,
    speed: c_int,
    frame_count: c_int,
    period: c_int,
    steps: c_int,
    cur: c_int,
    done: c_int,
    buf: *mut u8,
    prev: *mut u8,
    have_buf: c_int,
    pal: [TPalette; 256],
}

// ---------------------------------------------------------------------------
// Allocator mirrors (so buf/prev are freed by the same allocator the C
// `flic_done` would use — flic_done is Rust now, but the bytes must round-trip
// through one allocator).  alloc_zeroed mirrors C's malloc + memset(...,0).
// ---------------------------------------------------------------------------

fn alloc_zeroed_buf(n: usize) -> *mut u8 {
    if n == 0 {
        return ptr::null_mut();
    }
    let layout = core::alloc::Layout::from_size_align(n, 8).unwrap();
    (unsafe { alloc_zeroed(layout) }) as *mut u8
}

fn free_buf(p: *mut u8, n: usize) {
    if p.is_null() {
        return;
    }
    let layout = core::alloc::Layout::from_size_align(n.max(1), 8).unwrap();
    unsafe { dealloc(p, layout) };
}

// ---------------------------------------------------------------------------
// Little-endian readers.  Unsafe + offset-based: reads exactly like C (no
// bounds check), so the decoder behaves identically at chunk boundaries.
// ---------------------------------------------------------------------------

unsafe fn rd16(d: *const u8, o: usize) -> u16 {
    ((*d.add(o)) as u16) | (((*d.add(o + 1)) as u16) << 8)
}

unsafe fn rd32(d: *const u8, o: usize) -> u32 {
    ((*d.add(o)) as u32)
        | (((*d.add(o + 1)) as u32) << 8)
        | (((*d.add(o + 2)) as u32) << 16)
        | (((*d.add(o + 3)) as u32) << 24)
}

// ---------------------------------------------------------------------------
// Palette (COLOR_256 = 4, COLOR_64 = 11).
// ---------------------------------------------------------------------------

// Read one RGB triplet at `pos` (verbatim, or scaled <<2 for 6-bit COLOR_64).
unsafe fn read_rgb(d: *const u8, pos: usize, is_64bit: bool) -> (u8, u8, u8) {
    let (r, v, b) = (*d.add(pos), *d.add(pos + 1), *d.add(pos + 2));
    if is_64bit {
        (r << 2, v << 2, b << 2)
    } else {
        (r, v, b)
    }
}

// decode_palette(d, sdata, end, pal, is_64bit).
//
// BUG FIX (carried from C): skip and copy are single BYTES, not WORDS.
fn decode_palette(d: *const u8, sdata: usize, end: usize, pal: *mut TPalette, is_64bit: bool) {
    if pal.is_null() {
        return;
    }
    unsafe {
        let pal = core::slice::from_raw_parts_mut(pal, 256);
        let mut pos = sdata;

        if pos + 2 > end {
            return;
        }
        let cnt = rd16(d, pos) as usize;
        pos += 2; /* packet count */

        let mut i = 0usize;
        while i < cnt && pos + 2 <= end {
            let skip = *d.add(pos) as usize;
            pos += 1; /* skip is a BYTE */
            let copy = *d.add(pos) as usize;
            pos += 1; /* copy  is a BYTE */
            if copy == 0 {
                // fill the remaining entries starting at `skip`
                let mut j = skip;
                while j < 256 && pos + 3 <= end {
                    let (r, v, b) = read_rgb(d, pos, is_64bit);
                    pos += 3;
                    pal[j].r = r;
                    pal[j].v = v;
                    pal[j].b = b;
                    j += 1;
                }
                break;
            }
            let mut j = 0usize;
            while j < copy && pos + 3 <= end && (skip + j) < 256 {
                let (r, v, b) = read_rgb(d, pos, is_64bit);
                pos += 3;
                pal[skip + j].r = r;
                pal[skip + j].v = v;
                pal[skip + j].b = b;
                j += 1;
            }
            i += 1;
        }
    }
}

// ---------------------------------------------------------------------------
// Full-frame byte RLE (BYTE_RUN = 15).  A NEGATIVE count is a LITERAL run;
// a POSITIVE one replicates the single following byte.
// ---------------------------------------------------------------------------

fn decode_brun(d: *const u8, sdata: usize, end: usize, w: usize, h: usize, img: *mut u8) {
    if img.is_null() || w == 0 || h == 0 {
        return;
    }
    let img = unsafe { core::slice::from_raw_parts_mut(img, w * h) };
    let mut p = sdata;
    let mut idx = 0usize;
    let mut row = 0usize;

    while row < h && p < end {
        p += 1; /* ignore the per-line packet-count (FLI legacy) byte */
        let target = w * (row + 1);
        while p < end && idx < target {
            let cnt = (unsafe { *d.add(p) } as i8) as i32;
            p += 1;
            if cnt < 0 {
                // negative => literal run (|count| bytes copied in order)
                let n = (-cnt) as usize;
                let mut k = 0usize;
                while k < n && p < end && idx < target {
                    img[idx] = unsafe { *d.add(p) };
                    idx += 1;
                    p += 1;
                    k += 1;
                }
            } else {
                // positive => replicate the single following byte `cnt` times
                let v = unsafe { *d.add(p) };
                p += 1;
                let mut k = 0usize;
                while k < cnt as usize && idx < target {
                    img[idx] = v;
                    idx += 1;
                    k += 1;
                }
            }
        }
        row += 1;
    }
}

// ---------------------------------------------------------------------------
// One DELTA_FLI scan line.  Returns the new read position.
//
// DELTA_FLI has the OPPOSITE polarity to BYTE_RUN: a POSITIVE count is a
// LITERAL run and a NEGATIVE one replicates (neg_is_literal == true); the
// other interpretation (BRUN polarity) is neg_is_literal == false.  Both are
// tried; the correct one is the variant whose read position reaches the
// subchunk end.
// ---------------------------------------------------------------------------

fn decode_delta_line(
    d: *const u8,
    mut p: usize,
    end: usize,
    w: usize,
    line: usize,
    wrow: usize,
    img: *mut u8,
    neg_is_literal: bool,
) -> usize {
    if img.is_null() {
        return p;
    }
    unsafe {
        let npkt = *d.add(p) as usize;
        p += 1;
        let mut col: usize = 0;
        let mut i = 0usize;

        while i < npkt && p + 2 <= end {
            let skip = *d.add(p) as usize;
            p += 1;
            let count = (*d.add(p) as i8) as i32;
            p += 1;
            let mut c = count;
            if c > 127 {
                c -= 256; /* sign-expand the count byte */
            }
            col += skip;
            if neg_is_literal {
                // negative => literal, positive => replicate
                if c < 0 {
                    let n = (-c) as usize;
                    let mut k = 0usize;
                    while k < n && p + k < end && col < w {
                        let idx = (line as i64) * (wrow as i64) + (col as i64) + (k as i64);
                        *img.add(idx as usize) = *d.add(p + k);
                        k += 1;
                    }
                    p += n;
                    col += n;
                } else {
                    let v = *d.add(p);
                    p += 1;
                    let mut k = 0usize;
                    while k < c as usize && col < w {
                        let idx = (line as i64) * (wrow as i64) + (col as i64);
                        *img.add(idx as usize) = v;
                        col += 1;
                        k += 1;
                    }
                }
            } else {
                // positive => literal, negative => replicate (BRUN polarity)
                if c < 0 {
                    let v = *d.add(p);
                    p += 1;
                    let mut k = 0usize;
                    while k < (-c) as usize && col < w {
                        let idx = (line as i64) * (wrow as i64) + (col as i64);
                        *img.add(idx as usize) = v;
                        col += 1;
                        k += 1;
                    }
                } else {
                    let n = c as usize;
                    let mut k = 0usize;
                    while k < n && p + k < end && col < w {
                        let idx = (line as i64) * (wrow as i64) + (col as i64) + (k as i64);
                        *img.add(idx as usize) = *d.add(p + k);
                        k += 1;
                    }
                    p += n;
                    col += n;
                }
            }
            if col > w {
                break;
            }
            i += 1;
        }
        p
    }
}

// Decode one DELTA_FLI frame: leading WORDs are first-differing line and line
// count.  `base`, when non-NULL, is copied into `dst` first.  Returns the read
// position after the last consumed byte.
fn decode_delta(
    d: *const u8,
    sdata: usize,
    end: usize,
    w: usize,
    h: usize,
    base: *const u8,
    dst: *mut u8,
    neg_is_literal: bool,
) -> usize {
    let startline = unsafe { rd16(d, sdata) } as c_int as i32;
    let nlines = unsafe { rd16(d, sdata + 2) } as c_int as i32;
    let mut p = sdata + 4usize;
    let mut ln: i32 = 0;

    if !base.is_null() && w * h > 0 {
        unsafe { ptr::copy_nonoverlapping(base, dst, w * h) };
    }
    while ln < nlines {
        let line = startline + ln;
        if line < 0 || line >= h as i32 {
            ln += 1;
            continue;
        }
        p = decode_delta_line(d, p, end, w, line as usize, w, dst, neg_is_literal);
        ln += 1;
    }
    p
}

// ---------------------------------------------------------------------------
// Frame walk.
// ---------------------------------------------------------------------------

// Decode the FRAME_TYPE chunk at offset `off` into p->buf, decoding deltas on
// top of `base` (the previous frame, or NULL for the first frame).
fn flic_decode_frame(p: *mut FlicPlayer, d: *const u8, size: usize, off: usize, base: *const u8) {
    unsafe {
        let w = (*p).width as usize;
        let h = (*p).height as usize;
        if off + 16 > size {
            return;
        }
        let csize = rd32(d, off) as usize;
        if csize < 16 {
            return;
        }
        let mut end = off + csize;
        if end > size {
            end = size;
        }
        if base.is_null() && w * h > 0 {
            ptr::write_bytes((*p).buf, 0, w * h);
        }

        let mut sub = off + 16usize; /* skip the 16-byte FRAME_TYPE header */
        while sub + 6 <= end {
            let ssz = rd32(d, sub) as usize;
            let stype = rd16(d, sub + 4) as c_int;
            let sdata = sub + 6usize;
            if ssz < 6 {
                break;
            }
            if sdata > end {
                sub += ssz;
                continue;
            }

            let img = (*p).buf;
            if stype == 4 || stype == 11 {
                // COLOR_64 (type 11) is 6-bit and must be scaled; COLOR_256 (4) is 8-bit.
                decode_palette(d, sdata, end, (*p).pal.as_mut_ptr(), stype == 11);
            } else if stype == 15 {
                decode_brun(d, sdata, end, w, h, img);
            } else if stype == 12 {
                // DELTA_FLI: try both polarities; keep the one that consumes
                // the subchunk exactly to its end.  Variant A is decoded into a
                // scratch buffer, variant B directly into p->buf.
                let scratch = alloc_zeroed_buf(w * h);
                // `use_a` is only read inside the `else` branch below, where it
                // is always assigned by the if/else-if/else chain; the initial 0
                // is therefore never read.  It mirrors C's default-initialized
                // local, so silence the redundant-init lint here.
                #[allow(unused_assignments)]
                let mut use_a: i32 = 0;
                if scratch.is_null() {
                    // no scratch: decode the better-guess variant A in place
                    decode_delta(d, sdata, end, w, h, base, img, true);
                } else {
                    let pA = decode_delta(d, sdata, end, w, h, base, scratch, true);
                    let pB = decode_delta(d, sdata, end, w, h, base, img, false);
                    /*
                     * The correct DELTA_FLI polarity consumes the subchunk
                     * exactly to its end (up to the even-rounding padding
                     * byte).  Prefer an exact fit; if neither is exact,
                     * prefer the variant that does NOT overrun the subchunk
                     * (the under-consumer), because overrunning means it read
                     * past the boundary into the next chunk / padding and the
                     * pixels are garbage.  When both under-consume, keep the
                     * one whose read position is closer to `end`.
                     */
                    if pA == end {
                        use_a = 1;
                    } else if pB == end {
                        use_a = 0;
                    } else if pA > end && pB > end {
                        use_a = ((pA - end) < (pB - end)) as i32; /* smaller overrun */
                    } else if pA > end {
                        use_a = 0; /* A overruns, B safe */
                    } else if pB > end {
                        use_a = 1; /* B overruns, A safe */
                    } else {
                        use_a = (pA > pB) as i32; /* both under: closer */
                    }
                    if use_a != 0 && w * h > 0 {
                        ptr::copy_nonoverlapping(scratch, img, w * h);
                    }
                    free_buf(scratch, w * h);
                }
            } else if stype == 13 {
                // BLACK: p->buf is already zeroed when there is no base
            } else if stype == 16 {
                // FLI_COPY: uncompressed full frame
                let n = if (end - sdata) < (w * h) {
                    end - sdata
                } else {
                    w * h
                };
                if n > 0 {
                    ptr::copy_nonoverlapping(d.add(sdata), img, n);
                }
            }
            /* all other subchunks (LABEL, CEL_DATA, PSTAMP, ...) are ignored */

            sub += ssz;
            if ssz & 1 == 1 {
                sub += 1; /* even-rounding padding */
            }
        }
        (*p).have_buf = 1;
    }
}

// Count the real number of frames in the block by walking the FRAME_TYPE chunks
// from offset 128 to the end.  The Siriel DAT convention is that the header's
// `Frames` field is ONE LESS than the real count.
fn flic_count_frames(data: *const u8, size: usize) -> c_int {
    let mut pos: usize = 128;
    let mut cnt: c_int = 0;
    unsafe {
        while pos + 16 <= size {
            let csize = rd32(data, pos) as usize;
            if csize < 16 || pos + csize > size {
                break; /* no more real frames */
            }
            cnt += 1;
            pos += csize;
        }
    }
    cnt
}

// ---------------------------------------------------------------------------
// Exported surface (flic.h) — identical C ABI to the C engine expects.
// Guarded by cfg(rust_flic): when flic is still C, these are absent and the C
// ref lib provides the symbols instead.
// ---------------------------------------------------------------------------

#[cfg(rust_flic)]
#[no_mangle]
pub extern "C" fn flic_init(p: *mut FlicPlayer, data: *const u8, size: c_int) -> c_int {
    if p.is_null() || data.is_null() {
        return -1;
    }
    let size = size as usize;
    if size < 128 + 16 {
        return -1;
    }
    // memset(p, 0, sizeof(*p))
    unsafe {
        ptr::write_bytes(p as *mut u8, 0, core::mem::size_of::<FlicPlayer>());
    }

    unsafe {
        (*p).data = data;
        (*p).size = size as c_int;
        (*p).width = rd16(data, 8) as c_int;
        (*p).height = rd16(data, 10) as c_int;
        (*p).depth = rd16(data, 12) as c_int;
        if (*p).depth == 0 {
            (*p).depth = 8;
        }
        (*p).speed = rd32(data, 16) as c_int;

        let cf = flic_count_frames(data, size);
        (*p).frame_count = if cf > 0 { cf } else { 1 };

        // one frame every ~speed/70 s, at the C-C engine's ~30 steps/s.
        let period = ((*p).speed * 30) / 70;
        (*p).period = if period < 1 { 1 } else { period };

        let n = ((*p).width as usize)
            .checked_mul((*p).height as usize)
            .unwrap_or(0);
        let buf = alloc_zeroed_buf(n);
        let prev = alloc_zeroed_buf(n);
        if buf.is_null() || prev.is_null() {
            free_buf(buf, n);
            free_buf(prev, n);
            return -1;
        }
        (*p).buf = buf;
        (*p).prev = prev;
        // pal already zeroed by the initial write_bytes above.
        (*p).have_buf = 1;

        // frame 0 starts right after the header (FLI); palette + image.
        flic_decode_frame(p, data, size, 128, ptr::null());
        // prev = buf
        if n > 0 {
            ptr::copy_nonoverlapping(buf, prev, n);
        }
        (*p).cur = 1; /* frame 0 shown; next to decode is frame 1 */
        (*p).steps = 0;
        (*p).done = 0;
    }
    0
}

#[cfg(rust_flic)]
#[no_mangle]
pub extern "C" fn flic_done(p: *mut FlicPlayer) {
    if p.is_null() {
        return;
    }
    unsafe {
        let n = ((*p).width as usize)
            .checked_mul((*p).height as usize)
            .unwrap_or(0);
        free_buf((*p).buf, n);
        free_buf((*p).prev, n);
        (*p).buf = ptr::null_mut();
        (*p).prev = ptr::null_mut();
        (*p).have_buf = 0;
    }
}

#[cfg(rust_flic)]
#[no_mangle]
pub extern "C" fn flic_step(p: *mut FlicPlayer) -> c_int {
    if p.is_null() {
        return 1;
    }
    unsafe {
        if (*p).done != 0 {
            return 1;
        }
        (*p).steps += 1;
        if (*p).steps < (*p).period {
            return 0;
        }
        (*p).steps = 0;

        if (*p).cur >= (*p).frame_count {
            (*p).done = 1;
            return 1;
        }

        let size = (*p).size as usize;
        let cur = (*p).cur;
        // walk `cur` frame chunks from offset 128.  Use i64 so the C quirk
        // `pos += (csize < 16) ? (16 - pos) : csize` (which can set pos=16)
        // is reproduced exactly.
        let mut pos: i64 = 128;
        let mut i = 0i32;
        while i < cur as i32 && pos + 16 <= size as i64 {
            let csize = rd32((*p).data, pos as usize) as c_int;
            if csize < 16 {
                pos = 16;
            } else {
                pos += csize as i64;
            }
            i += 1;
        }

        if pos + 16 <= size as i64 {
            // decode on top of the previous frame; a void frame (csize==16)
            // has no subchunks so this leaves p->buf unchanged.
            flic_decode_frame(p, (*p).data, size, pos as usize, (*p).prev);
        }

        let n = ((*p).width as usize)
            .checked_mul((*p).height as usize)
            .unwrap_or(0);
        if n > 0 {
            ptr::copy_nonoverlapping((*p).buf, (*p).prev, n);
        }
        (*p).cur += 1;
        if (*p).cur >= (*p).frame_count {
            (*p).done = 1;
        }
    }
    0
}

#[cfg(rust_flic)]
#[no_mangle]
pub extern "C" fn flic_frame(p: *const FlicPlayer) -> *const u8 {
    if p.is_null() {
        return ptr::null();
    }
    unsafe { (*p).buf as *const u8 }
}

#[cfg(rust_flic)]
#[no_mangle]
pub extern "C" fn flic_pal(p: *const FlicPlayer) -> *const TPalette {
    if p.is_null() {
        return ptr::null();
    }
    unsafe { ptr::addr_of!((*p).pal) as *const TPalette }
}

#[cfg(rust_flic)]
#[no_mangle]
pub extern "C" fn flic_w(p: *const FlicPlayer) -> c_int {
    if p.is_null() {
        return 0;
    }
    unsafe { (*p).width }
}

#[cfg(rust_flic)]
#[no_mangle]
pub extern "C" fn flic_h(p: *const FlicPlayer) -> c_int {
    if p.is_null() {
        return 0;
    }
    unsafe { (*p).height }
}
