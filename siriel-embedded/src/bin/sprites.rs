//! sprites — the menu's animated selection indicator: the PANAK avatar.
//!
//! The original menu indicator (GAME.INC `choice` / siriel-c `menu.c`
//! `choice_step`) is the game's protagonist (the *panak*), NOT a generic
//! sprite: it is the `long_panak` character table `ar[]` (SIR_NUMS=52 cells),
//! loaded by the engine's `cc_load_pohyby` from the GZAL character sheet in
//! MAIN.DAT. The menu animates it by cycling `poloha` 0..35 and drawing
//! `ar[]` cell `poloha` next to the selected item
//! (`charakter`/`putseg2(x, y, 16, 16, poloha, 13, ar^)` — color 13 is the
//! transparent background).
//!
//! The embedded driver skips engine boot, but `level_menu::boot()` already
//! calls `cc_load_pohyby`, so the engine's `ar[]` table is populated before
//! the render loop runs. This module therefore draws the indicator straight
//! out of `engine_cc::cc_ar()` (the same `ar[]` the desktop menu uses) — no
//! separate sheet decode. Cells are palette indices into the global `palx`
//! (the GIF decoder ignores embedded palettes; "palx supplies colours"), so
//! the avatar's colors are consistent with the menu background.
//!
//! Draw: `draw_anim_cell_rgb565` — a no_std port of the engine's `putseg2`
//! draw step that writes a 16x16 cell straight into the panel's RGB565
//! framebuffer, converting palette indices via `palx` (same 8-bit -> 5/6/5
//! down-conversion as `blit_engine_frame`) and skipping the transparent color.

use siriel_rust::modules::engine_cc;
use siriel_rust::modules::engine_globals::palx;

const CELL: usize = 16; // cell width == height (ar[] cells are 16x16)
/// The menu avatar's animation length: GAME.INC `choice` cycles
/// `poloha` 0..35 (`inc(poloha); if poloha>35 then poloha:=0`), drawing
/// `ar[]` cell `poloha` each tick. Match that: 36 frames.
pub const WALK_FRAMES: usize = 36;

#[inline]
fn rgb565(r: u16, g: u16, b: u16) -> u16 {
    (r << 11) | (g << 5) | b
}

/// Draw `ar[]` cell `cell` at (x, y) into the panel's RGB565 framebuffer
/// (`render`, row stride `lcd_width` pixels), skipping `transparent`. A no_std
/// port of the engine's `putseg2` draw step: palette indices are converted via
/// `palx` with the same 8-bit -> 5/6/5 down-conversion as `blit_engine_frame`.
///
/// `cell` indexes the engine's `ar[]` (long_panak) table — cell `i` lives at
/// `ar[i*256 .. i*256+256]`. The caller must have run `cc_load_pohyby`
/// (level_menu::boot does) so the table is populated.
pub fn draw_anim_cell_rgb565(
    render: &mut [u8],
    lcd_width: usize,
    cell: usize,
    x: usize,
    y: usize,
    transparent: u8,
) {
    unsafe {
        // ar[] base pointer (the engine's long_panak table, 52*256 bytes).
        let ar = engine_cc::cc_ar();
        if ar.is_null() {
            return;
        }
        let cellp = ar.add(cell * CELL * CELL);
        let pal = &palx[..];
        for row in 0..CELL {
            for col in 0..CELL {
                let v = *cellp.add(row * CELL + col);
                if v != transparent {
                    let vi = v as usize;
                    let r = pal[vi * 3] as u16;
                    let g = pal[vi * 3 + 1] as u16;
                    let b = pal[vi * 3 + 2] as u16;
                    let c = rgb565(r >> 3, g >> 2, b >> 3);
                    let off = ((y + row) * lcd_width + (x + col)) * 2;
                    if off + 2 <= render.len() {
                        render[off..off + 2].copy_from_slice(&c.to_le_bytes());
                    }
                }
            }
        }
    }
}
