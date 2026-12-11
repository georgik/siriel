//! game_menu — the Siriel 3.5 INTRO MENU on the embedded display.
//!
//! A faithful, self-contained re-implementation of the intro menu for the
//! ESP32-S31 app, mirroring:
//!   * the MENU STRUCTURE + NAVIGATION of `siriel-rust/src/modules/menu.rs`
//!     (`show_intro_page` / `choice_init` / `choice_step` / `choice_result` —
//!     the port of GAME.INC): same items, same positions, same DOS hotkeys,
//!     same up/down/commit/ESC rules;
//!   * the FONT RENDERING of `siriel-rust/src/modules/engine_cc.rs`
//!     (`print_zoom_shadow` / `printzoom2` — the JxGRAF.PAS port): same index
//!     math, same MSB-first bit walk, same shadow + zoom, writing color
//!     indices into the engine's 8-bit `video_buffer`.
//!
//! ASSETS come from the flash-baked MAIN.DAT (via `flash_dat`, XIP):
//!   * `PALETA` — the 768-byte 256-color palette, copied verbatim into the
//!     engine's `palx` global (the exact buffer `blit_engine_frame` reads);
//!   * `FMOD`   — the 8x16 DAT bitmap font (header "4096 8 16 0" + 4096
//!     bitmap bytes at block offset 12), loaded into the engine's `fontik`
//!     global. `fontik[g*16 + row]` = row `row` of glyph `g`, one byte per
//!     row, MSB-first; a lit pixel is `byte >= 128`.
//!
//! This is the app-level menu (the full Tier 2/3 engine `menu.rs` is not
//! no_std yet); it keeps `siriel-rust` untouched so the parity basis stays.
//!
//! Edition 2024: only the engine `static mut` accesses (`palx` / `fontik`) are
//! wrapped in `unsafe`; the render primitives are safe functions.

use esp_println::println;
use siriel_rust::modules::engine_cc::{VB_H, VB_W};
use siriel_rust::modules::engine_globals::{fontik, palx};

use crate::{flash_dat, glogo};

// ---------------------------------------------------------------------------
// Font metrics (FMOD block header "4096 8 16 0": fdlzka=4096, fx=8, fy=16,
// ftransf=0 -> posuv=0). Verified against the baked MAIN.DAT at load time.
// ---------------------------------------------------------------------------

/// One-shot flag: report the menu image decode results on the first render only.
static IMAGE_REPORTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

const CHAR_DX: i32 = 8; // glyph width  (CharDX)
const CHAR_DY: i32 = 16; // glyph height (CharDY)
const POSUV: i32 = 0; // startchar (-ftransf)
const FMOD_HDR_OFFSET: usize = 12; // bitmap starts after "4096 8 16 0\0"

// ---------------------------------------------------------------------------
// Asset loading (MAIN.DAT -> engine palette + font globals)
// ---------------------------------------------------------------------------

/// Load the real PALETA (256 RGB triplets) from MAIN.DAT into the engine's
/// `palx` global. Mirrors `datx::palette_block` (verbatim 8-bit r,v,b).
pub fn load_palette() -> bool {
    let dat = match flash_dat::dat_bytes("MAIN.DAT") {
        Some(d) => d,
        None => return false,
    };
    let mut buf = [0u8; 768];
    let n = flash_dat::load_block(dat, "PALETA", &mut buf);
    if n != 768 {
        return false;
    }
    unsafe {
        let px = &mut palx[..];
        px.copy_from_slice(&buf);
    }
    true
}

/// Load the FMOD 8x16 bitmap font from MAIN.DAT into the engine's `fontik`
/// global. Mirrors `font_load_block` (BLOCKX.PAS): skip the NUL-terminated
/// "4096 8 16 0" header, copy the 4096 bitmap bytes to `fontik[0..4096]`.
pub fn load_font() -> bool {
    let dat = match flash_dat::dat_bytes("MAIN.DAT") {
        Some(d) => d,
        None => return false,
    };
    let (start, size) = match flash_dat::find_block(dat, "FMOD") {
        Some(v) => v,
        None => return false,
    };
    if size < FMOD_HDR_OFFSET as i64 {
        return false;
    }
    let block = &dat[start as usize..(start + size) as usize];
    // Sanity-check the header (fdlzka fx fy ftransf).
    let hdr_end = block[..FMOD_HDR_OFFSET]
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(FMOD_HDR_OFFSET);
    if &block[..hdr_end] != b"4096 8 16 0" {
        return false;
    }
    unsafe {
        let fk = &mut fontik[..];
        for i in 0..4096 {
            let src = FMOD_HDR_OFFSET + i;
            fk[i] = if src < block.len() { block[src] } else { 0 };
        }
    }
    true
}

/// Load palette + font; print a one-line status. Returns true if both loaded.
pub fn load_assets() -> bool {
    println!("BOOT-MARK: load_assets enter");
    let pal = load_palette();
    println!("BOOT-MARK: load_assets palette done");
    let font = load_font();
    println!("BOOT-MARK: load_assets font done");
    // Image presence checks (decoding happens per render).
    let glogo_ok = flash_dat::dat_bytes("MAIN.DAT")
        .and_then(|d| flash_dat::find_block(d, "GLOGO"))
        .is_some();
    let gtreep_ok = flash_dat::dat_bytes("SIRIEL35.DAT")
        .and_then(|d| flash_dat::find_block(d, "GTREEP"))
        .is_some();
    println!(
        "menu assets: PALETA {} FMOD {} GLOGO {} GTREEP {}",
        if pal { "OK" } else { "FAIL" },
        if font { "OK" } else { "FAIL" },
        if glogo_ok { "OK" } else { "FAIL" },
        if gtreep_ok { "OK" } else { "FAIL" }
    );
    if pal {
        unsafe {
            println!(
                "palette[0]={:?} [9]={:?} [11]={:?} [12]={:?} [14]={:?}",
                &palx[0..3],
                &palx[27..30],
                &palx[33..36],
                &palx[36..39],
                &palx[42..45]
            );
        }
    }
    pal && font
}

// ---------------------------------------------------------------------------
// Low-level pixel primitives (mirror engine_cc.rs fb_vput / cc_rectangle2).
// Safe: they only write through the borrowed back buffer.
// ---------------------------------------------------------------------------

/// Write one 8-bit pixel, clipped to the 640x480 buffer (fb_vput).
#[inline]
fn fb_vput(vb: &mut [u8], x: i32, y: i32, c: u8) {
    if x >= 0 && y >= 0 && (x as usize) < VB_W && (y as usize) < VB_H {
        vb[(y as usize) * VB_W + (x as usize)] = c;
    }
}

/// Fill the whole back buffer with one color index (fb_vfill).
fn fb_vfill(vb: &mut [u8], c: u8) {
    for p in vb.iter_mut() {
        *p = c;
    }
}

/// Filled rectangle [x1,x1+x2) x [y1,y1+y2) (cc_rectangle2).
fn cc_rectangle2(vb: &mut [u8], x1: i32, y1: i32, x2: i32, y2: i32, col: u8) {
    for dy in 0..y2 {
        for dx in 0..x2 {
            fb_vput(vb, x1 + dx, y1 + dy, col);
        }
    }
}

// ---------------------------------------------------------------------------
// JxGRAF font rendering (faithful ports of engine_cc.rs printzoom2 /
// print_zoom_shadow). Lit pixel = row byte MSB set; each lit pixel becomes a
// (zoomx+1) x zoomy rectangle; shadow drawn first at (x+px, y+py) in `col`.
// The only `unsafe` is the one shared reference to the engine's `fontik`.
// ---------------------------------------------------------------------------

fn printzoom2(
    vb: &mut [u8],
    s: &[u8],
    px: &mut i32,
    y: i32,
    textcolor: u8,
    zoomx: i32,
    zoomy: i32,
) {
    if CHAR_DX == 0 {
        return;
    }
    let fk = unsafe { &fontik };
    let byte_range = 1 + ((CHAR_DX - 1) >> 3); // 1 for an 8px font
    let mut b: u8 = 0;
    let mut lsign: i32 = 0;
    let len = s.len();
    for c in 1..=len {
        let byte = s[c - 1] as i32;
        // (char + posuv) * ByteRange * CDY - 1, all u32 (matches the port).
        let mut index = ((byte + POSUV) as u32) * (byte_range as u32) * (CHAR_DY as u32) - 1;
        for n in 0..CHAR_DY {
            for h in 0..CHAR_DX {
                if h & 7 == 0 {
                    index += 1;
                    b = if index <= 4096 { fk[index as usize] } else { 0 };
                }
                if b >= 128 {
                    let x0 = *px + (h + (c - 1) as i32 * CHAR_DX) * zoomx;
                    cc_rectangle2(vb, x0, y + n * zoomy, zoomx + 1, zoomy, textcolor);
                    if h > lsign {
                        lsign = h;
                    }
                }
                b = b << 1;
            }
        }
    }
    // Pascal: if s<>' ' then x := x + (lsign+3)*zoomx - chardx.
    if s.len() != 1 || s[0] != b' ' {
        *px = *px + (lsign + 3) * zoomx - CHAR_DX;
    }
}

/// print_zoom_shadow (JxGRAF.PAS): each glyph twice — a shadow at
/// (x+ppx, y+ppy) in `col` and the main glyph at (x, y) in `textcolor`, both
/// scaled by zoomx/zoomy.
fn print_zoom_shadow(
    vb: &mut [u8],
    mut x: i32,
    y: i32,
    s: &[u8],
    textcolor: u8,
    zoomx: i32,
    zoomy: i32,
    ppx: i32,
    ppy: i32,
    col: u8,
) {
    let mut xx = x + ppx;
    let yy = y + ppy;
    let mut one = [0u8; 1];
    for f in 0..s.len() {
        one[0] = s[f];
        printzoom2(vb, &one, &mut xx, yy, col, zoomx, zoomy); // shadow
        printzoom2(vb, &one, &mut x, y, textcolor, zoomx, zoomy); // main
        x += CHAR_DX;
        xx += CHAR_DX;
    }
}

// ---------------------------------------------------------------------------
// Menu structure + navigation (mirror menu.rs show_intro_page / choice_step)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct MenuItem {
    pub name: &'static str,
    pub x: i32,
    pub y: i32,
    pub k: u16, // DOS key word (hotkey = low byte)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Menu,
    Result,
}

pub struct MenuState {
    pub items: [MenuItem; 6],
    pub pocet: usize,
    pub ch_sel: usize, // 1-based current selection
    pub screen: Screen,
    pub result: i32, // 0 = ESC/cancel, else 1-based selected index
}

/// Build the intro menu (GAME.INC show_intro_page). The embedded build has a
/// single data disk (SIRIEL35.DAT), so `num_disks == 1` and the DATADISK item
/// is omitted — exactly as the C menu does for one disk.
pub fn menu_init() -> MenuState {
    let mut items = [MenuItem {
        name: "",
        x: 0,
        y: 0,
        k: 0,
    }; 6];
    let mut n = 0;
    items[n] = MenuItem {
        name: "Game",
        x: 270,
        y: 150,
        k: 0x2267,
    };
    n += 1;
    items[n] = MenuItem {
        name: "Info + Help",
        x: 270,
        y: 185,
        k: 0x1769,
    };
    n += 1;
    items[n] = MenuItem {
        name: "Hi-scores",
        x: 270,
        y: 220,
        k: 0x2368,
    };
    n += 1;
    // dat[4] 'DATADISK' only when num_disks > 1 (embedded: 1 disk -> skip).
    items[n] = MenuItem {
        name: "Quit",
        x: 280,
        y: 300,
        k: 0x1071,
    };
    n += 1;
    MenuState {
        items,
        pocet: n,
        ch_sel: 1,
        screen: Screen::Menu,
        result: 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Up,
    Down,
    /// Horizontal move (gameplay: LEFT = 0x4b00). In menus the selector
    /// treats Left/Right as Up/Down navigation, matching the original
    /// menu.c (`$4800,$4b00` -> dec, `$4d00,$5000` -> inc).
    Left,
    Right,
    Ok,
    Esc,
    Hotkey(u8),
}

/// One menu tick (choice_step): navigate / hotkey-jump / commit / cancel.
pub fn menu_step(state: &mut MenuState, action: MenuAction) {
    match state.screen {
        Screen::Menu => match action {
            MenuAction::Up => {
                if state.ch_sel > 1 {
                    state.ch_sel -= 1;
                }
            }
            MenuAction::Down => {
                if state.ch_sel < state.pocet {
                    state.ch_sel += 1;
                }
            }
            // Left/Right navigate like Up/Down in menus (original menu.c:
            // $4b00 decs ch_sel, $4d00 incs it).  Gameplay maps these to the
            // real LEFT/RIGHT move keys instead (see main.rs).
            MenuAction::Left => {
                if state.ch_sel > 1 {
                    state.ch_sel -= 1;
                }
            }
            MenuAction::Right => {
                if state.ch_sel < state.pocet {
                    state.ch_sel += 1;
                }
            }
            MenuAction::Hotkey(c) => {
                // Hotkey jump: match the item whose DOS key word's low byte is
                // c, select it, and commit (choice_step sets k:=Enter).
                for i in 0..state.pocet {
                    if (state.items[i].k as u8) == c {
                        state.ch_sel = i + 1;
                        state.result = state.ch_sel as i32;
                        state.screen = Screen::Result;
                        return;
                    }
                }
            }
            MenuAction::Ok => {
                state.result = state.ch_sel as i32;
                state.screen = Screen::Result;
            }
            MenuAction::Esc => {
                state.result = 0;
                state.screen = Screen::Result;
            }
        },
        Screen::Result => {
            // Any key returns to the menu (demo loop).
            state.screen = Screen::Menu;
            state.ch_sel = 1;
            state.result = 0;
        }
    }
}

/// Map a UART byte to a menu action (emulator `--inject` / serial input).
/// w/s/k/j navigate; Enter/Space commit; ESC cancels; g/i/h/q are the item
/// hotkeys (jump + commit), matching the DOS key words.
pub fn uart_byte_to_action(b: u8) -> Option<MenuAction> {
    match b {
        b'w' | b'W' | b'k' | b'K' => Some(MenuAction::Up),
        b's' | b'S' | b'j' | b'J' => Some(MenuAction::Down),
        // A/D = LEFT/RIGHT (matches host_window.c KEY_A->0x4b00, KEY_D->0x4d00).
        b'a' | b'A' => Some(MenuAction::Left),
        b'd' | b'D' => Some(MenuAction::Right),
        b'\r' | b'\n' | b' ' => Some(MenuAction::Ok),
        0x1b => Some(MenuAction::Esc),
        b'g' | b'i' | b'h' | b'q' => Some(MenuAction::Hotkey(b)),
        _ => None,
    }
}

impl MenuState {
    pub fn screen_name(&self) -> &'static str {
        match self.screen {
            Screen::Menu => "MENU",
            Screen::Result => "RESULT",
        }
    }

    /// Top-left position of the animated selection indicator (a 16x16 PANAK
    /// avatar frame from the engine's ar[] character table — see sprites.rs)
    /// for the currently selected item, or None
    /// when not on the Menu screen. The item text is drawn at (item.x, item.y)
    /// with zoom 2x2 (16x32 per glyph), so the sprite sits just left of the
    /// text, vertically centred on it.
    pub fn indicator_pos(&self) -> Option<(i32, i32)> {
        if self.screen != Screen::Menu || self.pocet == 0 {
            return None;
        }
        let item = &self.items[(self.ch_sel - 1).min(self.pocet - 1)];
        Some((item.x - 20, item.y + 8))
    }
}

// ---------------------------------------------------------------------------
// Rendering (into the engine's indexed 640x480 video_buffer)
// ---------------------------------------------------------------------------

/// Render the current menu state into the indexed back buffer. Full redraw
/// each frame (the C menu redraws incrementally; a full redraw is simpler and
/// correct on the S31). Selected item highlighted (color 12), others color 9.
pub fn menu_render(vb: &mut [u8], state: &MenuState) {
    fb_vfill(vb, 0); // color 0 = black background
    match state.screen {
        Screen::Menu => {
            // siriel-c show_intro_page paint order:
            //   draw_it(intro_obr, 0, 0)        -- GTREEP background from the
            //                                     datadisk (SIRIEL35.DAT),
            //                                     death_color 256 = no recycle
            //   set_death_color(13);
            //   draw_gif_block_pub('GLOGO', 460, 100)  -- logo, index 13 is
            //                                     the transparent colour
            //   set_death_color(256);
            if !IMAGE_REPORTED.load(core::sync::atomic::Ordering::Relaxed) {
                let bg = glogo::draw_siriel_block(vb, "GTREEP", 0, 0, 256);
                let logo = glogo::draw_main_block(vb, "GLOGO", 460, 100, 13);
                IMAGE_REPORTED.store(true, core::sync::atomic::Ordering::Relaxed);
                println!(
                    "menu images: GTREEP {} GLOGO {}",
                    if bg { "OK" } else { "FAIL" },
                    if logo { "OK" } else { "FAIL" }
                );
            } else {
                glogo::draw_siriel_block(vb, "GTREEP", 0, 0, 256);
                glogo::draw_main_block(vb, "GLOGO", 460, 100, 13);
            }
            // Version line: print_zoom_shadow(250, 20, version, 14, 2, 2, 3, 3, 0)
            print_zoom_shadow(vb, 250, 20, b"SIRIEL 3.5", 14, 2, 2, 3, 3, 0);
            // DISK line: print_zoom_shadow(230, 60, "DISK: "+meno, 11, 1, 2, 3, 3, 0)
            print_zoom_shadow(vb, 230, 60, b"DISK: SIRIEL35", 11, 1, 2, 3, 3, 0);
            // Menu items: norm_it (col 9) / hi_it (col 12), zoom 2x2, shadow (3,3).
            for i in 0..state.pocet {
                let item = &state.items[i];
                let col = if i + 1 == state.ch_sel { 12 } else { 9 };
                print_zoom_shadow(vb, item.x, item.y, item.name.as_bytes(), col, 2, 2, 3, 3, 0);
            }
            // Control hint (small, dim) — not in the DOS original, useful here.
            print_zoom_shadow(
                vb,
                150,
                430,
                b"W/S:MOVE  ENTER:OK  ESC:BACK",
                7,
                1,
                1,
                2,
                2,
                0,
            );
        }
        Screen::Result => {
            if state.result == 0 {
                print_zoom_shadow(vb, 240, 200, b"CANCELLED", 14, 2, 2, 3, 3, 0);
            } else {
                let item = &state.items[(state.result as usize - 1).min(state.pocet - 1)];
                print_zoom_shadow(vb, 200, 180, b"SELECTED:", 14, 2, 2, 3, 3, 0);
                print_zoom_shadow(vb, 200, 220, item.name.as_bytes(), 12, 2, 2, 3, 3, 0);
            }
            print_zoom_shadow(vb, 220, 400, b"PRESS ANY KEY", 7, 1, 1, 2, 2, 0);
        }
    }
}
