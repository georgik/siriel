//! gifdat — the shared no_std Jx1/GIF LZW image decoder.
//!
//! A direct port of the GIF/LZW decoder cluster in `engine_cc.rs`
//! (`cc_draw_gif_block_dat`, the BLOCKX.PAS:416 decoder) to a
//! no_std form with a minimal backend seam:
//!
//!   * INPUT is an already-loaded DAT block (`block: &[u8]`) — the caller
//!     supplies the bytes (embedded: MAIN.DAT / SIRIEL35.DAT from the flash
//!     DATA partition via `flash_dat`; desktop: datx). No DAT-format logic
//!     lives here, so this module has ZERO dependencies beyond `core`/`alloc`
//!     and the caller's back buffer. This is the seam identified for datx
//!     Tier 3:
//!     `find_block`/`block_size`/`load_array` are pure `&[u8]` operations,
//!     the decoder only needs the block bytes.
//!   * OUTPUT: palette INDICES written into the caller's indexed back buffer
//!     via a clipped `fb_vput` — exactly like `cc_write_linepos` → `fb_vput`.
//!     The GIF's own colour table is read but NOT used (same as the engine:
//!     the real colours come from `palx` at RGB565 blit time).
//!   * TRANSPARENCY: the engine's `death_color` recycle — a decoded pixel
//!     equal to `death_color` is replaced by whatever is already at the
//!     target position (`cc_getpixel`). `death_color = 256` disables the
//!     recycle (siriel-c's default); the intro screen uses 13 around GLOGO.
//!
//! The C control flow is kept verbatim (labels → `break 'decode`, nested
//! GetBlock/UnpackImage state → function-scope locals). The only allocations
//! are the LZW workspaces (Vec via the host allocator).
//!
//! Consumers:
//!   * siriel-embedded `glogo.rs` (intro GLOGO logo + GTREEP menu background)
//!   * desktop builds via the `no_std` feature (same code path)

use alloc::{vec, vec::Vec};

#[cfg(test)]
mod tests {
    use super::*;

    // The real DATs — the ORIGINAL files from the DOS distribution, read
    // straight from their canonical home (no duplicated copies to keep in
    // sync). The storage location is defined once, in the repo-root
    // `data_dir` pointer file (consumed by siriel-embedded/build.rs and
    // verify_data_partition.sh); if it ever moves, update the path below to
    // match. Same files the embedded build bakes into flash.
    static MAIN_DAT: &[u8] = include_bytes!("../../../siriel-3.5-dos/BIN/MAIN.DAT");
    static SIRIEL35_DAT: &[u8] = include_bytes!("../../../siriel-3.5-dos/BIN/SIRIEL35.DAT");

    /// Minimal DAT record-table lookup (mirrors flash_dat::find_block /
    /// datx's record scan: u16 record count, then 16-byte records of
    /// 8-byte key + i32 start + i32 size). Test-only helper.
    fn find_block(dat: &[u8], key: &str) -> Option<(usize, usize)> {
        let n = u16::from_le_bytes([dat[0], dat[1]]) as usize;
        for i in 0..n {
            let off = 2 + i * 16;
            if off + 16 > dat.len() {
                break;
            }
            let k = &dat[off..off + 8];
            let end = k.iter().position(|&b| b == 0).unwrap_or(8);
            if &k[..end] == key.as_bytes() {
                let start =
                    i32::from_le_bytes([dat[off + 8], dat[off + 9], dat[off + 10], dat[off + 11]]);
                let size = i32::from_le_bytes([
                    dat[off + 12],
                    dat[off + 13],
                    dat[off + 14],
                    dat[off + 15],
                ]);
                if start >= 0 && size >= 0 {
                    return Some((start as usize, size as usize));
                }
            }
        }
        None
    }

    fn decode(dat: &[u8], key: &str, death_color: i32) -> Option<Vec<u8>> {
        let (start, size) = find_block(dat, key)?;
        if start + size > dat.len() {
            return None;
        }
        let mut vb = vec![0u8; 640 * 480];
        let ok = draw_gif_block(
            &mut vb,
            640,
            480,
            &dat[start..start + size],
            0,
            0,
            death_color,
        );
        if ok {
            Some(vb)
        } else {
            None
        }
    }

    /// The intro logo (verified on ESP32-S31 hardware): decodes, and its
    /// pixels land inside the 640x480 buffer at the expected offset.
    #[test]
    fn glogo_decodes() {
        let vb = decode(MAIN_DAT, "GLOGO", 13).expect("GLOGO decode failed");
        // The logo is drawn at (460,100) in the app; here we decode at (0,0),
        // so just require that some non-background pixels were produced.
        let nonzero = vb.iter().filter(|&&p| p != 0).count();
        assert!(nonzero > 100, "GLOGO produced too few pixels: {}", nonzero);
    }

    /// The main-menu background (CONFIG [INTROOBR]=>GTREEP, 640x480 Jx1):
    /// the block that failed on the ESP32-S31 before the codesize2 fix.
    #[test]
    fn gtreep_decodes() {
        let vb = decode(SIRIEL35_DAT, "GTREEP", 256).expect("GTREEP decode failed");
        let nonzero = vb.iter().filter(|&&p| p != 0).count();
        assert!(
            nonzero > 1000,
            "GTREEP produced too few pixels: {}",
            nonzero
        );
    }

    /// GANIM / GTEXT / GVECI / GOUTRO — the other SIRIEL35.DAT Jx1 blocks
    /// the engine decodes (anim sheet, texture, objects, outro).
    #[test]
    fn other_jx1_blocks_decode() {
        for key in ["GANIM", "GTEXT", "GVECI", "GOUTRO"] {
            decode(SIRIEL35_DAT, key, 256).unwrap_or_else(|| panic!("{} decode failed", key));
        }
    }

    /// GANIM (the avatar sprite sheet, CONFIG [ANIM]=>GANIM) decodes to a
    /// 320x32 sheet and carves into 40 16x16 cells (20 cols x 2 rows). Cell 0
    /// (object 0, walk frame 0) must use color 13 as its transparent
    /// background (the engine draws anim cells with putseg2 col=13).
    #[test]
    fn ganim_carves_to_40_cells() {
        let (start, size) = find_block(SIRIEL35_DAT, "GANIM").expect("no GANIM");
        let mut sheet = vec![0u8; 320 * 32];
        let ok = draw_gif_block(
            &mut sheet,
            320,
            32,
            &SIRIEL35_DAT[start..start + size],
            0,
            0,
            256,
        );
        assert!(ok, "GANIM decode failed");
        let mut anim = vec![0u8; 40 * 256];
        let carved = carve_sheet(&sheet, 320, 20, 2, 16, 16, &mut anim);
        assert_eq!(carved, 40, "expected 40 cells carved");
        // Cell 0 must contain the transparent color 13 (background) plus some
        // sprite colors — i.e. it is not all-zero and not all-one-color.
        let cell0 = &anim[0..256];
        assert!(cell0.contains(&13), "cell 0 missing transparent color 13");
        // Count distinct colors without std collections (no_std-friendly test).
        let mut seen = [false; 256];
        for &c in cell0 {
            seen[c as usize] = true;
        }
        let distinct = seen.iter().filter(|&&s| s).count();
        assert!(distinct > 2, "cell 0 looks empty: {} distinct", distinct);
    }
}

// wordmasktable / inctable / starttable — byte-identical to engine.c's
// `static const` arrays.
const WORDMASKTABLE: [u16; 16] = [
    0x0000, 0x0001, 0x0003, 0x0007, 0x000F, 0x001F, 0x003F, 0x007F, 0x00FF, 0x01FF, 0x03FF, 0x07FF,
    0x0FFF, 0x1FFF, 0x3FFF, 0x7FFF,
];
const INCTABLE: [i32; 5] = [8, 8, 4, 2, 0];
const STARTTABLE: [i32; 5] = [0, 4, 2, 1, 0];

/// Carve a sprite sheet into flat 16-bit-index cells — the no_std analogue of
/// `cc_load_anim`'s getseg loop (engine_cc.c:2187 / engine_cc.rs:3736).
///
/// The sheet is `sheet` (row stride `sheet_w`); the cell grid is `cols` x
/// `rows` cells of `cell_w` x `cell_h`. Cell `i` (row `i / cols`, col `i %
/// cols`) is copied row-major into `out[i * cell_w * cell_h ..]`. This is the
/// exact copy math `getseg` performs for the anim sheet (square cells), so the
/// resulting flat table matches the engine's `anim[]` layout (cell `i` = the
/// sprite the engine addresses as `anim[i*256..]`).
///
/// Returns the number of cells carved (bounded by `out.len()`).
pub fn carve_sheet(
    sheet: &[u8],
    sheet_w: usize,
    cols: usize,
    rows: usize,
    cell_w: usize,
    cell_h: usize,
    out: &mut [u8],
) -> usize {
    let cell_sz = cell_w * cell_h;
    let mut carved = 0;
    for ff in 0..rows {
        for f in 0..cols {
            let num = f + ff * cols;
            let base = num * cell_sz;
            if base + cell_sz > out.len() {
                return carved;
            }
            let gx = f * cell_w;
            let gy = ff * cell_h;
            for row in 0..cell_h {
                let src = (gy + row) * sheet_w + gx;
                if src + cell_w > sheet.len() {
                    return carved;
                }
                out[base + row * cell_w..base + (row + 1) * cell_w]
                    .copy_from_slice(&sheet[src..src + cell_w]);
            }
            carved += 1;
        }
    }
    carved
}

/// Write one 8-bit pixel, clipped to the (vb_w x vb_h) buffer (fb_vput mirror).
#[inline]
fn fb_vput(vb: &mut [u8], vb_w: usize, vb_h: usize, x: i32, y: i32, c: u8) {
    if x >= 0 && y >= 0 && (x as usize) < vb_w && (y as usize) < vb_h {
        vb[(y as usize) * vb_w + (x as usize)] = c;
    }
}

/// cc_getpixel mirror — read the pixel already at (x, y) in the back buffer
/// (used for the death_color recycle).
#[inline]
fn getpixel(vb: &[u8], vb_w: usize, vb_h: usize, x: i32, y: i32) -> u8 {
    if x >= 0 && y >= 0 && (x as usize) < vb_w && (y as usize) < vb_h {
        vb[(y as usize) * vb_w + (x as usize)]
    } else {
        0
    }
}

/// Decode a Jx1/GIF DAT block and draw it as palette indices at (fromx, fromy)
/// into the indexed back buffer `vb` (vb_w x vb_h), with the death_color
/// recycle. Returns true if a frame was decoded without error.
///
/// Mirror of `cc_draw_gif_block_dat(dat, kluc, fromx, fromy)` with the DAT
/// lookup factored out into the caller (the `block` parameter is exactly what
/// `dat_load_array(dat, kluc, ...)` would have returned).
pub fn draw_gif_block(
    vb: &mut [u8],
    vb_w: usize,
    vb_h: usize,
    block: &[u8],
    fromx: i32,
    fromy: i32,
    death_color: i32,
) -> bool {
    let blksz = block.len();

    let mut workspace1: Vec<u8> = vec![0u8; 4096]; /* thashbyte[4096] */
    let mut workspace2: Vec<u8> = vec![0u8; 4096];
    let mut workspace3: Vec<i32> = vec![0; 4096]; /* thashword[4096] */
    let mut gif_block: [u8; 256] = [0; 256];
    let mut line_gif: [u8; 1024] = [0; 1024];
    let mut gif_header: [u8; 13] = [0; 13];
    let mut loc_pal: [u8; 768] = [0; 768]; /* read, unused (palx supplies colours) */

    // Assigned exactly once by the image-block below; every path that reads
    // them passes through that assignment (`break 'decode` paths skip the
    // reads), so they are declared uninitialised on purpose.
    let interlaced: bool;
    let image_width: i32;
    let image_height: i32;
    let mut line_nb: i32 = 0;
    let mut currentx: i32 = 0;
    let mut byt: i32 = 0;
    let mut ch: u8 = 0;
    let mut decoded_any = false;

    // GIF_GET(dst,nb): read nb bytes from block+pos into dst.  Mirrors
    // BLOCKX.get (false on a short read, like ioresult<>0).
    let mut pos: usize = 0;
    macro_rules! gif_get {
        ($dst:expr, $nb:expr) => {{
            let nb: usize = $nb;
            if pos + nb > blksz {
                false
            } else {
                let d: &mut [u8] = $dst;
                // nb may be smaller than the destination buffer (C copies
                // exactly nb bytes, e.g. LZW sub-blocks of 1..255 bytes).
                d[..nb].copy_from_slice(&block[pos..pos + nb]);
                pos += nb;
                true
            }
        }};
    }
    macro_rules! gif_get1 {
        ($dst:expr) => {{
            if pos + 1 > blksz {
                false
            } else {
                $dst = block[pos] as _;
                pos += 1;
                true
            }
        }};
    }

    // ---- header ------------------------------------------------------
    'decode: {
        if !gif_get!(gif_header.as_mut_slice(), 13) {
            break 'decode;
        }
        /* signature must be 'GIF' or 'Jx1' */
        if !(gif_header[0] == b'G' && gif_header[1] == b'I' && gif_header[2] == b'F'
            || gif_header[0] == b'J' && gif_header[1] == b'x' && gif_header[2] == b'1')
        {
            break 'decode;
        }

        {
            let flg = gif_header[10] as i32;
            let color_bits = (flg & 7) + 1;
            if flg & 128 != 0 {
                /* global palette present */
                if !gif_get!(loc_pal.as_mut_slice(), (3 * (1 << color_bits)) as usize) {
                    break 'decode;
                }
            }
        }

        // Block loop (BLOCKX: While (ch=',') or (ch='!') or (ch=#0)).  Walks
        // the image-data-separators ',' (each followed by a 9-byte packed
        // ImageBlock) and any '!' extensions, until the image block.
        loop {
            let mut iblock: [u8; 9] = [0; 9];

            if !gif_get1!(ch) {
                break 'decode;
            }

            if ch == b'!' {
                /* SkipExtension */
                let mut ext: u8 = 0;
                let mut sk: u8 = 0;
                if !gif_get1!(ext) {
                    break 'decode;
                }
                match ext {
                    0x01 => {
                        /* graphic extension */
                        let mut gbuf: [u8; 13] = [0; 13];
                        if !gif_get!(gbuf.as_mut_slice(), 13) {
                            break 'decode;
                        }
                        if !gif_get1!(sk) {
                            break 'decode;
                        }
                        while sk > 0 {
                            let mut eb: [u8; 256] = [0; 256];
                            let mut nn: usize = sk as usize;
                            if nn > 256 {
                                nn = 256;
                            }
                            if !gif_get!(eb.as_mut_slice(), nn) {
                                break 'decode;
                            }
                            if !gif_get1!(sk) {
                                break 'decode;
                            }
                        }
                    }
                    0xf9 => {
                        let mut gbuf: [u8; 6] = [0; 6];
                        if !gif_get!(gbuf.as_mut_slice(), 6) {
                            break 'decode;
                        }
                    }
                    0xfe => {
                        let mut sk2: u8 = 0;
                        let mut eb: [u8; 256] = [0; 256];
                        if !gif_get1!(sk2) {
                            break 'decode;
                        }
                        while sk2 > 0 {
                            let mut nn: usize = sk2 as usize;
                            if nn > 256 {
                                nn = 256;
                            }
                            if !gif_get!(eb.as_mut_slice(), nn) {
                                break 'decode;
                            }
                            if !gif_get1!(sk2) {
                                break 'decode;
                            }
                        }
                    }
                    0xff => {
                        let mut gbuf: [u8; 12] = [0; 12];
                        if !gif_get!(gbuf.as_mut_slice(), 12) {
                            break 'decode;
                        }
                        if !gif_get1!(sk) {
                            break 'decode;
                        }
                        while sk > 0 {
                            let mut eb: [u8; 256] = [0; 256];
                            let mut nn: usize = sk as usize;
                            if nn > 256 {
                                nn = 256;
                            }
                            if !gif_get!(eb.as_mut_slice(), nn) {
                                break 'decode;
                            }
                            if !gif_get1!(sk) {
                                break 'decode;
                            }
                        }
                    }
                    _ => {
                        let mut sk3: u8 = 0;
                        let mut eb: [u8; 256] = [0; 256];
                        if !gif_get1!(sk3) {
                            break 'decode;
                        }
                        let mut nn: usize = sk3 as usize;
                        if nn > 256 {
                            nn = 256;
                        }
                        if nn != 0 {
                            if !gif_get!(eb.as_mut_slice(), nn) {
                                break 'decode;
                            }
                        }
                    }
                }
                continue;
            }

            if ch != b',' {
                continue;
            } /* ch==#0 (or other): no-op, loop */

            // ',' : Get(ImageBlock,9).
            if !gif_get!(iblock.as_mut_slice(), 9) {
                break 'decode;
            }
            // ImageBlock = {Left,Top,Width,Height:Word; flags:Byte}.
            image_width = (iblock[4] as i32) | ((iblock[5] as i32) << 8);
            image_height = (iblock[6] as i32) | ((iblock[7] as i32) << 8);
            let ibflags = iblock[8];
            if ibflags & 0x80 != 0 {
                /* local colour table */
                let cb2 = (ibflags & 0x07) as i32 + 1;
                if !gif_get!(loc_pal.as_mut_slice(), (3 * (1 << cb2)) as usize) {
                    break 'decode;
                }
            }
            interlaced = (ibflags & 0x40) != 0;
            // c:=0; Get(c,1); the compression bits feed the LZW decode.
            if !gif_get1!(ch) {
                break 'decode;
            }
            break; /* single-frame image found */
        }

        // UnpackImage(bitmap, bits) -- flattened LZW decode.  All state is
        // local exactly as the nested GetBlock/UnpackImage procedures share it.
        {
            let bits = ch as i32; /* compression bits */
            let bits2 = 1 << bits;
            let mut nextcode = bits2 + 2;
            let mut codesize = bits + 1;
            let mut codesize2 = 1 << codesize;
            let mut oldcode: i32 = -1;
            let mut oldtoken: i32 = -1;
            let mut p: usize = 0;
            let mut q: usize = 0;
            let mut bitsleft: i32 = 8;
            let mut pass: i32 = 0;
            let mut gif_error: i32 = 0;

            loop {
                if bitsleft == 8 {
                    p += 1;
                    if p >= q {
                        let mut blocksize: i32 = 0;
                        if !gif_get1!(blocksize) {
                            gif_error = 1;
                            break;
                        }
                        if blocksize <= 0 {
                            gif_error = 1;
                            break;
                        }
                        p = 0;
                        if !gif_get!(gif_block.as_mut_slice(), blocksize as usize) {
                            gif_error = 1;
                            break;
                        }
                        q = blocksize as usize;
                    }
                    bitsleft = 0;
                }
                let mut thiscode: i32 = gif_block[p] as i32;
                let mut currentcode = codesize + bitsleft;
                if currentcode <= 8 {
                    gif_block[p] = (gif_block[p] as u32 >> codesize as u32) as u8;
                    bitsleft = currentcode;
                } else {
                    p += 1;
                    if p >= q {
                        let mut blocksize: i32 = 0;
                        if !gif_get1!(blocksize) {
                            gif_error = 1;
                            break;
                        }
                        if blocksize <= 0 {
                            gif_error = 1;
                            break;
                        }
                        p = 0;
                        if !gif_get!(gif_block.as_mut_slice(), blocksize as usize) {
                            gif_error = 1;
                            break;
                        }
                        q = blocksize as usize;
                    }
                    thiscode = thiscode | ((gif_block[p] as i32) << (8 - bitsleft));
                    if currentcode <= 16 {
                        bitsleft = currentcode - 8;
                    } else {
                        p += 1;
                        if p >= q {
                            let mut blocksize: i32 = 0;
                            if !gif_get1!(blocksize) {
                                gif_error = 1;
                                break;
                            }
                            if blocksize <= 0 {
                                gif_error = 1;
                                break;
                            }
                            p = 0;
                            if !gif_get!(gif_block.as_mut_slice(), blocksize as usize) {
                                gif_error = 1;
                                break;
                            }
                            q = blocksize as usize;
                        }
                        thiscode = thiscode | ((gif_block[p] as i32) << (16 - bitsleft));
                        bitsleft = currentcode - 16;
                    }
                    gif_block[p] = (gif_block[p] as u32 >> bitsleft as u32) as u8;
                }
                thiscode &= WORDMASKTABLE[codesize as usize] as i32;
                currentcode = thiscode;
                if thiscode == bits2 + 1 {
                    break;
                } /* clear code */
                if thiscode > nextcode {
                    gif_error = 1;
                    break;
                }
                if thiscode == bits2 {
                    /* reset code */
                    nextcode = bits2 + 2;
                    codesize = bits + 1;
                    codesize2 = 1 << codesize; /* engine_cc.c:4296 — refresh on reset */
                    oldtoken = -1;
                    oldcode = -1;
                    continue;
                }
                let mut u: usize = 0;
                if thiscode == nextcode {
                    if oldcode == -1 {
                        gif_error = 1;
                        break;
                    }
                    workspace1[u] = oldtoken as u8;
                    u += 1;
                    thiscode = oldcode;
                }
                while thiscode >= bits2 {
                    workspace1[u] = workspace2[thiscode as usize];
                    u += 1;
                    thiscode = workspace3[thiscode as usize];
                }
                oldtoken = thiscode;

                loop {
                    /* put(thiscode,1) with death_color recycle */
                    let mut val = thiscode;
                    if val == death_color {
                        val = getpixel(vb, vb_w, vb_h, fromx + currentx, fromy + line_nb) as i32;
                    }
                    line_gif[currentx as usize] = val as u8;
                    decoded_any = true;
                    currentx += 1;
                    if currentx >= image_width {
                        // cc_write_linepos: flush the scanline via fb_vput.
                        for i in 0..image_width {
                            fb_vput(
                                vb,
                                vb_w,
                                vb_h,
                                fromx + i,
                                fromy + line_nb,
                                line_gif[i as usize],
                            );
                        }
                        currentx = 0;
                    }
                    byt += 1;
                    if byt >= image_width {
                        byt = 0;
                        if interlaced {
                            line_nb += INCTABLE[pass as usize];
                            if line_nb >= image_height {
                                pass += 1;
                                line_nb = STARTTABLE[pass as usize];
                            }
                        } else {
                            line_nb += 1;
                        }
                    }
                    if u <= 0 {
                        break;
                    }
                    u -= 1;
                    thiscode = workspace1[u] as i32;
                }
                if (nextcode < 4096) && (oldcode != -1) {
                    workspace3[nextcode as usize] = oldcode;
                    workspace2[nextcode as usize] = oldtoken as u8;
                    nextcode += 1;
                    if (nextcode >= codesize2) && (codesize < 12) {
                        codesize += 1;
                        codesize2 = 1 << codesize;
                    }
                }
                oldcode = currentcode;
            }
            if gif_error != 0 {
                return false;
            }
        }
    }
    decoded_any
}
