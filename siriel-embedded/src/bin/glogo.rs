//! glogo — flash-DAT convenience wrappers around the SHARED no_std image
//! decoder `siriel_rust::modules::gifdat` (the direct port of engine_cc's
//! `cc_draw_gif_block_dat`, BLOCKX.PAS:416).
//!
//! The decoder itself lives in siriel-rust (`src/modules/gifdat.rs`, wired
//! into the no_std module tree) so desktop and embedded share the SAME image
//! code. This module only supplies the embedded backend seam: the block
//! bytes come from the flash DATA partition via `flash_dat` (PSRAM copy,
//! served by name — NOT XIP) instead of datx's file reader — the seam
//! (datx's find_block/block_size/load_array are pure `&[u8]` operations; the
//! decoder only needs the block bytes).
//!
//! Used by the intro menu (game_menu.rs), mirroring siriel-c's
//! show_intro_page paint order:
//!   * `GTREEP` from SIRIEL35.DAT at (0, 0) with death_color 256 (no recycle)
//!     — the main-menu background (CONFIG `[INTROOBR]=>GTREEP`, drawn by
//!     `draw_it(intro_obr, 0, 0)` from g_level_dat = SIRIEL35.DAT);
//!   * `GLOGO` from MAIN.DAT at (460, 100) with death_color 13 — the logo
//!     (`set_death_color(13); draw_gif_block_pub("GLOGO", 460, 100);`).
//!
//! This is the first GRAPHICAL asset (not font) decoded in no_std — the same
//! decoder path the desktop engine uses for every `draw_it` /
//! `draw_gif_block` call, so it unlocks sprites, cutscenes, hi-scores
//! screens etc. for the embedded build.

use siriel_rust::modules::engine_cc::{VB_H, VB_W};
use siriel_rust::modules::gifdat;

use crate::flash_dat;

/// Decode the `key` block from the named flash-baked DAT and draw it as
/// palette indices at (fromx, fromy) into the indexed back buffer, with the
/// death_color recycle (256 = off). Returns true if a frame was decoded.
pub fn draw_dat_block(
    vb: &mut [u8],
    dat_name: &str,
    key: &str,
    fromx: i32,
    fromy: i32,
    death_color: i32,
) -> bool {
    let dat = match flash_dat::dat_bytes(dat_name) {
        Some(d) => d,
        None => return false,
    };
    let (start, size) = match flash_dat::find_block(dat, key) {
        Some(v) => v,
        None => return false,
    };
    if size <= 0 || (start + size) as usize > dat.len() {
        return false;
    }
    gifdat::draw_gif_block(
        vb,
        VB_W,
        VB_H,
        &dat[start as usize..(start + size) as usize],
        fromx,
        fromy,
        death_color,
    )
}

/// Convenience: draw the `key` block from MAIN.DAT (siriel-c's
/// `cc_draw_gif_block_pub`). Returns true if a frame was decoded.
pub fn draw_main_block(vb: &mut [u8], key: &str, fromx: i32, fromy: i32, death_color: i32) -> bool {
    draw_dat_block(vb, "MAIN.DAT", key, fromx, fromy, death_color)
}

/// Convenience: draw the `key` block from SIRIEL35.DAT (the datadisk —
/// siriel-c's `draw_it` path via g_level_dat, e.g. the GTREEP menu
/// background). Returns true if a frame was decoded.
pub fn draw_siriel_block(
    vb: &mut [u8],
    key: &str,
    fromx: i32,
    fromy: i32,
    death_color: i32,
) -> bool {
    draw_dat_block(vb, "SIRIEL35.DAT", key, fromx, fromy, death_color)
}
