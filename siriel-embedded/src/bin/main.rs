//! siriel-embedded — the Siriel 3.5 engine core on ESP32-S31 + 800x480 RGB LCD.
//!
//! Architecture:
//!   * the ENGINE is the `siriel-rust` crate consumed as a path dependency
//!     with `default-features = false, features = ["no_std"]` — the shared
//!     no_std engine (`siriel_rust::modules`): flat globals (`video_buffer`,
//!     `palx`, …), FLI decoder, C-API boundary, menus, level loader, AND the
//!     engine_cc run loop (engine_press_key_core / engine_step_core);
//!   * the DISPLAY layer is a hand-rolled esp-hal LCD_CAM DPI scan-out: a
//!     64-byte-aligned RGB565 framebuffer in PSRAM looped forever by a DMA
//!     descriptor ring started once before the render loop (embedded-graphics
//!     is used ONLY by the optional "frame-counter" debug overlay);
//!   * the engine's indexed 640x480 surface (`video_buffer` + `palx`, the
//!     exact buffers the C baseline's `fb_expand()` consumes) is blitted to
//!     the panel every frame: 8-bit r,v,b → 5/6/5, centered with an 80 px
//!     letterbox (800-480 panel vs 640x480 engine).
//!
//! Memory: the engine's ~2 MB of flat globals are placed in PSRAM by the
//! `.siriel.bss` link section (siriel-psram.x) and zeroed at boot by
//! `zero_engine_bss()` — internal RAM (~442 KB) only holds code, small
//! statics, the DMA descriptor array and the stack.
//!
//! NAVIGATION vs GAMEPLAY (option B+): the intro menu (game_menu.rs) and the
//! level selector (level_menu.rs, wrapping the SHARED siriel-rust
//! game_menu_select_level) are hand-rolled and HW-verified; when the selector
//! commits on a level, the render loop drives the REAL engine run loop
//! (engine_press_key_core + engine_step_core + blit) for gameplay and
//! engine-owned dialogs.
//!
//! Build: `cargo build --release`.  Flash: `cargo run --release` — the
//! .cargo config routes it through the espbrew cluster runner.

#![no_std]
#![no_main]
// The engine flat globals are `static mut` (C-ABI fidelity — the C baseline
// owns them as plain globals). The render path deliberately takes references
// to them; the lint is allowed crate-wide for that reason.
#![allow(static_mut_refs)]

extern crate alloc;

// `Box` is only used by allocate_framebuffer, which diag-minimal replaces
// with a statically reserved PSRAM framebuffer.
#[cfg(not(feature = "diag-minimal"))]
use alloc::boxed::Box;
use alloc::vec;
// `format!` is only used by the frame-counter overlay (feature-gated).
#[cfg(feature = "frame-counter")]
use alloc::format;

// embedded-graphics is ONLY used by the on-screen frame-counter overlay
// (feature "frame-counter", disabled by default). Gate the imports so a
// default build has no unused-import warnings.
#[cfg(feature = "frame-counter")]
use embedded_graphics::{
    mono_font::{MonoTextStyleBuilder, ascii::FONT_10X20},
    pixelcolor::Rgb565,
    prelude::*,
    text::{Alignment, Baseline, Text, TextStyleBuilder},
};

use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    dma::{
        BurstConfig, DmaDescriptor, DmaTxBuffer, ExternalBurstConfig, InternalBurstConfig, Owner,
        Preparation,
        aligned::{DmaAlignedMut, DmaAlignedRef, InternalMemory},
        descriptor_count,
    },
    gpio::Level,
    lcd_cam::{
        LcdCam,
        lcd::{
            ClockMode, Phase, Polarity,
            dpi::{Config, Dpi, Format, FrameTiming},
        },
    },
    psram::Psram,
    time::Rate,
    timer::timg::TimerGroup,
    usb::otg::{Usb, embassy_usb_host::Driver as UsbHostDriver},
};
// Panel-enable output: only constructed in non-diag-minimal builds (diag-minimal
// uses the NoDisp stand-in and never touches GPIO38).
#[cfg(not(feature = "diag-minimal"))]
use esp_hal::gpio::{Output, OutputConfig};
use esp_println::println;
use static_cell::ConstStaticCell;

// ---- embassy runtime + USB keyboard input ----------------------------------
// main is `#[esp_rtos::main] async fn main(spawner)`; the USB HID keyboard
// runs as an embassy task that decodes boot-protocol key reports into
// game_menu::MenuAction values and pushes them into KEY_ACTIONS, which the
// render loop drains every iteration (same menu_step path as UART input).
use embassy_executor::Spawner;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel};
use embassy_usb_host::{
    BusRoute, BusState,
    class::hid::{HidHost, KeyboardReport, PROTOCOL_BOOT},
};

// DAT backend (the first data disk: MAIN.DAT + SIRIEL35.DAT): the DATs live
// in a dedicated flash DATA partition, copied to PSRAM at boot and served by
// name — the embedded analogue of the wasm DAT_CACHE. See flash_dat.rs.
mod flash_dat;

// The Siriel 3.5 intro menu (structure + navigation from menu.rs, JxGRAF font
// rendering from engine_cc.rs), rendered into the engine's indexed surface
// using the REAL PALETA + FMOD assets baked in MAIN.DAT. See game_menu.rs.
mod game_menu;

// no_std Jx1/GIF LZW image decoder (port of engine_cc's cc_draw_gif_block_dat,
// reading flash-baked MAIN.DAT blocks) — first GRAPHICAL asset path in no_std.
// Draws the intro GLOGO logo. See glogo.rs.
mod glogo;

// The menu's animated selection indicator: the PANAK avatar drawn from the
// engine's ar[] (long_panak) table — the same sheet the desktop menu uses.
// See sprites.rs.
mod sprites;

// The SECOND menu: the level selector (engine state 12), driven through the
// SHARED siriel-rust game_menu_select_level module — the same code the desktop
// engine runs. Boot wires the no_std datx seam + load235 level list + GLIST
// frame; the render loop maps USB keys to DOS key-words and drives the
// selector through the engine's g_step_key seam. See level_menu.rs.
mod level_menu;

// ---- the engine (siriel-rust no_std crate) --------------------------------
use siriel_rust::modules::engine_cc::{self, VB_H, VB_W};
use siriel_rust::modules::engine_globals::{palx, video_buffer};
use siriel_rust::modules::game_menu_password;

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("PANIC: {}", info);
    loop {
        core::hint::spin_loop();
    }
}

// -----------------------------------------------------------------------------
// Display geometry (korovo panel: 800x480 RGB565 over LCD_CAM DPI)
// -----------------------------------------------------------------------------

const LCD_WIDTH: usize = 800;
const LCD_HEIGHT: usize = 480;
const FRAME_BYTES: usize = LCD_WIDTH * LCD_HEIGHT * 2;

// Panel timing per the two WORKING references for this exact board:
// the ESP-IDF Korvo-1 BSP (BSP_DISPLAY_PANEL_RGB_TIMING in
// repos/display/managed_components/espressif__esp32_s31_korvo_1) and the
// weather-advisor Rust example (repos/weather-advisor/src/display.rs).
// Both agree: HSYNC pulse 40 / back porch 40 / front porch 48,
// VSYNC pulse 23 / back porch 32 / front porch 13. The old 4/8/8 values
// (copied from the Conway reference) are outside this panel's spec.
const HSYNC_WIDTH: usize = 40;
const H_BACK_PORCH: usize = 40;
const H_FRONT_PORCH: usize = 48;

const VSYNC_WIDTH: usize = 23;
const V_BACK_PORCH: usize = 32;
const V_FRONT_PORCH: usize = 13;

// Pixel clock: 18 MHz (~35 fps at 928x548 clocks/frame). Both working
// references use 18 MHz (ESP-IDF BSP: pclk_hz = 18 MHz from PLL_F160M).
const PIXEL_CLOCK_MHZ: u32 = 18;

const DMA_ALIGNMENT: usize = 64;
// Conservative maximum descriptor chunk for 64-byte alignment.
const DESCRIPTOR_CHUNK: usize = 4096 - DMA_ALIGNMENT;

// -----------------------------------------------------------------------------
// Continuous scan-out ring (weather-advisor pattern)
// -----------------------------------------------------------------------------
//
// A bare RGB panel has NO frame memory: it displays whatever LCD_CAM is
// clocking out at this instant. When the DMA stream stops, the glass goes
// dark — which is why the one-shot diagnostic frames showed nothing. Both
// working references keep the stream running forever (`next_frame_en`) over a
// descriptor ring that loops back to its first descriptor, refreshing the
// panel continuously (~35 Hz) with no CPU involvement.
//
// The first row is split into 64-byte descriptors so the DMA position can be
// resolved down to 32 pixels; the rest uses the largest burst-aligned chunk.
const ROW_BYTES: usize = LCD_WIDTH * 2;
const FINE_CHUNK: usize = 64;
const FINE_DESCRIPTORS: usize = ROW_BYTES / FINE_CHUNK;
const RING_DESCRIPTOR_COUNT: usize =
    FINE_DESCRIPTORS + descriptor_count(FRAME_BYTES - ROW_BYTES, DESCRIPTOR_CHUNK);

static RING_DESCRIPTORS: ConstStaticCell<InternalMemory<[DmaDescriptor; RING_DESCRIPTOR_COUNT]>> =
    ConstStaticCell::new(InternalMemory::new(
        [DmaDescriptor::EMPTY; RING_DESCRIPTOR_COUNT],
    ));

/// Byte offset and length of ring descriptor `i`.
const fn ring_chunk(i: usize) -> (usize, usize) {
    if i < FINE_DESCRIPTORS {
        (i * FINE_CHUNK, FINE_CHUNK)
    } else {
        let offset = ROW_BYTES + (i - FINE_DESCRIPTORS) * DESCRIPTOR_CHUNK;
        let left = FRAME_BYTES - offset;
        (
            offset,
            if left < DESCRIPTOR_CHUNK {
                left
            } else {
                DESCRIPTOR_CHUNK
            },
        )
    }
}

/// Dump LCD_CAM + GDMA TX-channel registers — hard evidence of whether the
/// DPI engine is actually running (VSYNC events in `lc_dma_int_st`, timing
/// registers) and whether the DMA ring is moving (`out_dscr` changes between
/// samples). Blank screen + backlight on means either the panel gets no sync
/// at all, or sync+data but the data is black; this tells us which.
fn dump_lcd_regs(tag: &str) {
    let lcd = esp_hal::peripherals::LCD_CAM::regs();
    let clock = lcd.lcd_clock().read();
    let user = lcd.lcd_user().read();
    let misc = lcd.lcd_misc().read();
    let ctrl = lcd.lcd_rgb_ctrl().read();
    let h = lcd.lcd_rgb_horizontal().read();
    let v = lcd.lcd_rgb_vertical().read();
    let int_st = lcd.lc_dma_int_st().read();
    println!(
        "REGS[{}]: clock={:08x} clk_en={} sel={} div_num={} div_a={} div_b={} equ={} out_edge={} | user={:08x} start={} update={} | misc={:08x}",
        tag,
        clock.bits(),
        clock.clk_en().bit(),
        clock.lcd_clk_sel().bits(),
        clock.lcd_clkm_div_num().bits(),
        clock.lcd_clkm_div_a().bits(),
        clock.lcd_clkm_div_b().bits(),
        clock.lcd_clk_equ_sysclk().bit(),
        clock.lcd_ck_out_edge().bit(),
        user.bits(),
        user.lcd_start().bit(),
        user.lcd_update().bit(),
        misc.bits(),
    );
    println!(
        "REGS[{}]: ctrl={:08x} vsync_w={} hsync_w={} v_idle={} h_idle={} de_idle={} | h_act={} h_tot={} v_act={} v_tot={} | int_st={:08x}",
        tag,
        ctrl.bits(),
        ctrl.lcd_vsync_width().bits(),
        ctrl.lcd_hsync_width().bits(),
        ctrl.lcd_vsync_idle_pol().bit(),
        ctrl.lcd_hsync_idle_pol().bit(),
        ctrl.lcd_de_idle_pol().bit(),
        h.lcd_ha_width().bits(),
        h.lcd_ht_width().bits(),
        v.lcd_va_height().bits(),
        v.lcd_vt_height().bits(),
        int_st.bits(),
    );
    let gdma = esp_hal::peripherals::AXI_GDMA::regs();
    let ch = gdma.out_ch(0);
    println!(
        "REGS[{}]: gdma0 out_dscr={:08x} out_state={:08x} out_conf0={:08x} out_link1={:08x} outfifo={:08x}",
        tag,
        ch.out_dscr().read().bits(),
        ch.out_state().read().bits(),
        ch.out_conf0().read().bits(),
        ch.out_link1().read().bits(),
        ch.outfifo_status().read().bits(),
    );
    // Clock gating: is the LCD_CAM core clock actually enabled?
    let mem_lp = esp_hal::peripherals::HP_SYS::regs()
        .lcdcam_mem_lp_ctrl()
        .read();
    let lcd_ctrl0 = esp_hal::peripherals::HP_SYS_CLKRST::regs()
        .lcdcam_lcd_ctrl0()
        .read();
    let lcdcam_ctrl0 = esp_hal::peripherals::HP_SYS_CLKRST::regs()
        .lcdcam_lcdcam_ctrl0()
        .read();
    println!(
        "REGS[{}]: mem_lp={:08x} (force={} en={}) lcd_ctrl0={:08x} (clk_en={} src={} div={}) lcdcam_ctrl0={:08x} (clk_en={})",
        tag,
        mem_lp.bits(),
        mem_lp.lcdcam_mem_lp_force_ctrl().bit(),
        mem_lp.lcdcam_mem_lp_en().bit(),
        lcd_ctrl0.bits(),
        lcd_ctrl0.clk_en().bit(),
        lcd_ctrl0.clk_src_sel().bits(),
        lcd_ctrl0.clk_div_num().bits(),
        lcdcam_ctrl0.bits(),
        lcdcam_ctrl0.clk_en().bit(),
    );
}

/// Stand-in for the panel-enable output in `diag-minimal` builds:
/// weather-advisor (proven working) never drives GPIO38, so this mode leaves
/// the pin completely untouched.
#[cfg(feature = "diag-minimal")]
struct NoDisp;
#[cfg(feature = "diag-minimal")]
impl NoDisp {
    fn set_high(&mut self) {}
}

/// Writes back CPU cache lines covering `bytes` so the DMA sees fresh data.
fn dma_writeback(bytes: &[u8]) {
    if let Ok(region) = DmaAlignedRef::new(bytes) {
        region.writeback();
    }
}

// -----------------------------------------------------------------------------
// Dirty-chunk publishing (weather-advisor pattern)
// -----------------------------------------------------------------------------
//
// The old loop copied + cache-writeback the WHOLE 768 KB framebuffer every
// frame while the continuous scan-out DMA read the same PSRAM at ~36 MB/s.
// On this board PSRAM "has little headroom" (weather-advisor): the periodic
// write burst starved the LCD_CAM DMA and the panel rolled / lost sync —
// especially once the USB host interrupts joined the bus load.
//
// Instead we track WHICH 64-byte chunks (one cache line = 32 pixels) changed
// and copy + write back only those. For a mostly-static menu that is a few KB
// per frame instead of 768 KB — the scan-out never feels the traffic.

/// Dirty-tracking granularity: one 64-byte chunk (cache line, 32 pixels).
const DIRTY_CHUNK: usize = DMA_ALIGNMENT;
const DIRTY_CHUNKS: usize = FRAME_BYTES / DIRTY_CHUNK;
const DIRTY_WORDS: usize = (DIRTY_CHUNKS + 63) / 64;

/// Bitmap of dirty 64-byte chunks (one bit per chunk).
type DirtyMap = [u64; DIRTY_WORDS];

/// Region the embedded-graphics overlay can touch (title + frame counter at
/// (6,4) with FONT_10X20 — generous bounds). Only used by the frame-counter
/// overlay (feature-gated, off by default).
#[cfg(feature = "frame-counter")]
const OVERLAY_DIRTY_W: usize = 400;
#[cfg(feature = "frame-counter")]
const OVERLAY_DIRTY_H: usize = 40;

/// Animated selection indicator: a 16x16 PANAK avatar frame (from the engine's
/// ar[] table) drawn next to the selected menu item. The clean background under
/// it is cached once per content change so each animation tick only restores
/// that small rect + redraws the sprite + marks just it dirty (no full
/// re-publish).
const IND_W: usize = 16;
const IND_H: usize = 16;
const IND_BYTES: usize = IND_W * IND_H * 2; // RGB565
/// Advance the avatar animation frame every N render ticks (the menu cycles
/// the 36 ar[] cells, GAME.INC `poloha` 0..35).
const ANIM_TICKS: u32 = 4;

/// Mark the pixel rectangle [x0,y0)..[x1,y1) dirty (clipped to the panel).
fn mark_rect(dirty: &mut DirtyMap, x0: usize, y0: usize, x1: usize, y1: usize) {
    let x0 = x0.min(LCD_WIDTH);
    let y0 = y0.min(LCD_HEIGHT);
    let x1 = x1.min(LCD_WIDTH);
    let y1 = y1.min(LCD_HEIGHT);
    for y in y0..y1 {
        let b0 = (y * LCD_WIDTH + x0) * 2;
        let b1 = (y * LCD_WIDTH + x1) * 2;
        let first = b0 / DIRTY_CHUNK;
        let last = (b1 - 1) / DIRTY_CHUNK;
        let mut c = first;
        while c <= last {
            dirty[c / 64] |= 1u64 << (c % 64);
            c += 1;
        }
    }
}

/// Mark the whole frame dirty (first frame / full re-render).
fn mark_all(dirty: &mut DirtyMap) {
    for w in dirty.iter_mut() {
        *w = u64::MAX;
    }
}

/// Copy + cache-writeback ONLY the dirty chunks from the staging buffer into
/// the scan-out framebuffer, then clear the map. Chunks are 64-byte aligned,
/// so every writeback region is cache-line aligned.
fn publish_dirty(fb: &mut [u8], render: &[u8], dirty: &mut DirtyMap) {
    for (w, word) in dirty.iter_mut().enumerate() {
        let mut bits = *word;
        while bits != 0 {
            let bit = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            let c = w * 64 + bit;
            // The bitmap is padded to whole words (DIRTY_WORDS * 64 >=
            // DIRTY_CHUNKS); never touch chunks past the framebuffer end.
            if c >= DIRTY_CHUNKS {
                continue;
            }
            let off = c * DIRTY_CHUNK;
            fb[off..off + DIRTY_CHUNK].copy_from_slice(&render[off..off + DIRTY_CHUNK]);
            dma_writeback(&fb[off..off + DIRTY_CHUNK]);
        }
        *word = 0;
    }
}

/// A frame buffer whose DMA descriptors form a ring: the DMA never finishes
/// and the LCD scans it out over and over (port of weather-advisor's
/// `RingFrameBuf`, adapted to this esp-hal version).
struct RingFrameBuf {
    descriptors: DmaAlignedMut<'static, [DmaDescriptor]>,
    framebuffer: *mut u8,
    /// The first transfer writes back the whole buffer; later restarts rely
    /// on callers having written back their changes.
    started: bool,
}

impl RingFrameBuf {
    fn new(mut descriptors: DmaAlignedMut<'static, [DmaDescriptor]>, framebuffer: *mut u8) -> Self {
        let first = descriptors.as_mut_ptr();
        for (i, desc) in descriptors.iter_mut().enumerate() {
            let (offset, len) = ring_chunk(i);
            desc.set_owner(Owner::Dma);
            desc.set_suc_eof(false);
            desc.set_size(len);
            desc.set_length(len);
            // SAFETY: offset + len <= FRAME_BYTES.
            desc.buffer = unsafe { framebuffer.add(offset) };
            desc.next = if i + 1 == RING_DESCRIPTOR_COUNT {
                first
            } else {
                // SAFETY: i + 1 is still inside the array.
                unsafe { first.add(i + 1) }
            };
        }
        Self {
            descriptors,
            framebuffer,
            started: false,
        }
    }
}

// SAFETY: the descriptors cover exactly FRAME_BYTES of a buffer that stays
// valid for the rest of the program, every chunk is burst-aligned, and the
// owner check is disabled because the ring never hands descriptors back.
unsafe impl DmaTxBuffer for RingFrameBuf {
    type View = RingFrameBuf;
    type Final = RingFrameBuf;

    fn prepare(&mut self) -> Preparation {
        // Descriptors live in cached internal RAM, the pixels in cached PSRAM.
        self.descriptors.writeback();
        if !self.started {
            self.started = true;
            // SAFETY: the frame buffer is FRAME_BYTES long.
            dma_writeback(unsafe { core::slice::from_raw_parts(self.framebuffer, FRAME_BYTES) });
        }
        Preparation {
            start: self.descriptors.as_mut_ptr(),
            accesses_psram: true,
            burst_transfer: BurstConfig {
                external_memory: ExternalBurstConfig::Size64,
                internal_memory: InternalBurstConfig::Enabled,
            },
            check_owner: Some(false),
            auto_write_back: false,
        }
    }

    fn into_view(self) -> Self::View {
        self
    }

    fn from_view(view: Self::View) -> Self::Final {
        view
    }
}

// The engine surface is 640x480 (VB_W x VB_H); the panel is 800 wide →
// center it horizontally (letterbox pillars).
const X_OFFSET: usize = (LCD_WIDTH - VB_W) / 2;

/// Minimum render-loop pace in milliseconds. The engine steps ONCE per frame,
/// so this IS the game speed; it is a MINIMUM — if the frame workload (engine
/// step + blit + publish) exceeds it, frames are workload-bound and this costs
/// nothing. 20 ms ≈ 50 fps (was 33 ms ≈ 30 fps, which the user still found
/// slow — "286 feel"). Tune together with the PERF frame-work log lines.
const RENDER_PACE_MS: u64 = 20;

/// How often (in frames) the averaged frame-workload (us) is logged.
const PERF_REPORT_EVERY: u32 = 60;

// -----------------------------------------------------------------------------
// Engine PSRAM section (.siriel.bss — NOLOAD, zeroed at boot)
// -----------------------------------------------------------------------------

unsafe extern "C" {
    static _siriel_bss_start: u8;
    static _siriel_bss_end: u8;
}

/// Heap start: the first 64-byte-aligned address after the engine BSS.
const fn heap_start_of(bss_end: usize) -> usize {
    (bss_end + DMA_ALIGNMENT - 1) & !(DMA_ALIGNMENT - 1)
}

/// Zero the engine's PSRAM-resident flat globals.
///
/// The `.siriel.bss` section (frame_rgb, g_flic_block, video_buffer,
/// g_handle4, g_te, anim, ar, fontik, palx, g_flic — ~2 MB) is NOLOAD: the
/// startup code does not touch it, but the engine expects its globals to
/// start zeroed (C baseline semantics). Must run AFTER PSRAM init and
/// BEFORE anything reads/writes the engine surface.
fn zero_engine_bss() {
    unsafe {
        let start = core::ptr::addr_of!(_siriel_bss_start) as usize;
        let end = core::ptr::addr_of!(_siriel_bss_end) as usize;
        if end > start {
            core::ptr::write_bytes(start as *mut u8, 0, end - start);
        }
    }
}

// -----------------------------------------------------------------------------
// DMA framebuffer (PSRAM, 64-byte aligned — korovo pattern)
// -----------------------------------------------------------------------------

#[cfg(not(feature = "diag-minimal"))]
fn allocate_framebuffer() -> DmaAlignedMut<'static, [u8]> {
    // Extra bytes let us align the start of the framebuffer.
    // The allocation remains valid for the application's lifetime.
    let allocation: &'static mut [u8] =
        Box::leak(vec![0u8; FRAME_BYTES + DMA_ALIGNMENT - 1].into_boxed_slice());

    let offset = allocation.as_ptr().align_offset(DMA_ALIGNMENT);
    assert!(offset < DMA_ALIGNMENT);

    let pixels = &mut allocation[offset..offset + FRAME_BYTES];

    assert_eq!(pixels.as_ptr() as usize % DMA_ALIGNMENT, 0);
    assert_eq!(pixels.len() % DMA_ALIGNMENT, 0);

    DmaAlignedMut::new(pixels).expect("Framebuffer is not DMA-aligned")
}

// -----------------------------------------------------------------------------
// indexed → RGB565 blit (engine surface → panel framebuffer)
// -----------------------------------------------------------------------------

fn rgb565(r: u16, g: u16, b: u16) -> u16 {
    (r << 11) | (g << 5) | b
}

/// Blit the engine's indexed 640x480 surface (`video_buffer` + `palx`) into
/// the panel's RGB565 framebuffer, centered with an 80 px letterbox.
///
/// Mirrors the C baseline's `fb_expand()` (`frame_rgb[i] = palx[video_buffer[i]]`)
/// with the 8-bit → 5/6/5 down-conversion the RGB565 panel needs.
fn blit_engine_frame(render: &mut [u8]) {
    // Letterbox pillars: BLACK. Fill ONLY the two pillar strips — the game
    // area is written below. (The old whole-buffer fill wrote the 614 KB game
    // area TWICE per frame: once as bg, once as game pixels.) The strips are
    // refilled every call so every path (menu / selector / gameplay / diag)
    // stays correct without extra state; 153 KB is far cheaper than 768 KB.
    // NOTE: was rgb565(16,16,16) "dark gray", but green is the 6-bit channel
    // (16/63 is darker than red/blue 16/31) so it rendered DARK PURPLE. Pure
    // black (0,0,0) is what the user asked for.
    let bg = rgb565(0, 0, 0).to_le_bytes();
    for y in 0..LCD_HEIGHT {
        let row = y * LCD_WIDTH;
        for px in render[row * 2..(row + X_OFFSET) * 2].chunks_exact_mut(2) {
            px.copy_from_slice(&bg);
        }
        for px in render[(row + X_OFFSET + VB_W) * 2..(row + LCD_WIDTH) * 2].chunks_exact_mut(2) {
            px.copy_from_slice(&bg);
        }
    }

    // Palette -> RGB565 lookup table (256 entries, 512 B, stays cache-hot).
    // Rebuilt each call from palx (cheap: 256*3 loads) so FLI palette cycling
    // is picked up automatically. The hot loop then does ONE indexed load per
    // pixel instead of three palx byte-loads + shift/OR math — the single
    // biggest cut in per-frame PSRAM read traffic (307K px * 3 fewer loads).
    let mut lut = [0u16; 256];
    unsafe {
        let pal = &palx[..];
        for i in 0..256 {
            let r = pal[i * 3] as u16;
            let g = pal[i * 3 + 1] as u16;
            let b = pal[i * 3 + 2] as u16;
            // 8-bit palette -> RGB565 (5/6/5). Green keeps its full 6 bits
            // (>>2, matching the DOS VGA 6-bit DAC); red/blue take the top 5
            // (>>3).
            lut[i] = rgb565(r >> 3, g >> 2, b >> 3);
        }

        let vb = &video_buffer[..];
        let dst = render.as_mut_ptr() as *mut u16;
        for y in 0..VB_H {
            let src = y * VB_W;
            let dst_row = y * LCD_WIDTH + X_OFFSET;
            for x in 0..VB_W {
                let idx = *vb.get_unchecked(src + x) as usize & 0xff;
                // RGB565 is stored little-endian; one u16 store writes both
                // bytes (no slice bounds-check / 2-byte copy per pixel).
                *dst.add(dst_row + x) = lut[idx];
            }
        }
    }
}

// -----------------------------------------------------------------------------
// Partial redraw: dirty-row blit (PERF round 3)
// -----------------------------------------------------------------------------
//
// The original Pascal engine (siriel-3.5-dos LOAD235.PAS) was heavily
// optimized for partial redraws: `redraw(param)` gated the full
// `clear_bitmap(screen)` behind `param`, `redraw3` cleared ONLY the 640x416
// playfield rectangle (preserving the bottom HUD strip), and `redraw_score`
// repainted just the score text. The C/Rust engine baseline still does a full
// 640x480 `draw_state` every frame, so the engine's indexed surface is mostly
// static during gameplay (level tiles + bottom HUD barely change).
//
// This optimization exploits that WITHOUT touching the engine (siriel-c
// parity preserved): per-row FNV-1a checksums of `video_buffer`. Only rows
// whose checksum changed are expanded into `render_buffer` (which persists,
// so unchanged rows keep valid RGB565) and marked dirty for the publish DMA.
// A palette change (or first frame / gameplay re-entry) forces a full pass.

/// Per-row blit state for the dirty-row optimization.
struct RowBlitState {
    /// FNV-1a checksum of each video_buffer row from the last blit pass.
    sums: [u32; VB_H],
    /// Checksum of palx from the last pass; a change forces a full blit
    /// (every RGB565 pixel depends on the palette).
    palx_sum: u32,
    /// False until the first blit pass (or a gameplay re-entry) -> full blit.
    primed: bool,
}

impl RowBlitState {
    fn new() -> Self {
        RowBlitState {
            sums: [0; VB_H],
            palx_sum: 0,
            primed: false,
        }
    }
}

/// FNV-1a 32-bit checksum over a video_buffer row (640 bytes = 160 u32 words).
fn row_checksum(row: &[u8]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    let mut chunks = row.chunks_exact(4);
    for w in chunks.by_ref() {
        h ^= u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
        h = h.wrapping_mul(0x0100_0193);
    }
    for &b in chunks.remainder() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// Checksum over the whole palette (768 bytes).
fn palx_checksum() -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    unsafe {
        for &b in palx.iter() {
            h ^= b as u32;
            h = h.wrapping_mul(0x0100_0193);
        }
    }
    h
}

/// Dirty-row variant of `blit_engine_frame`: expands ONLY video_buffer rows
/// whose checksum changed since the last pass, and marks only those rows
/// dirty for `publish_dirty`. Unchanged rows keep their existing RGB565 in
/// `render_buffer` (it persists across frames). The letterbox pillars are
/// refilled only on a forced (full) pass — they are static too.
///
/// Traffic cut vs the full blit: the 307 KB row-checksum read replaces the
/// 614 KB game-area write + 307 KB expanded read/write for unchanged rows,
/// and the publish DMA moves only changed rows instead of the full 640x480.
fn blit_engine_frame_dirty(render: &mut [u8], dirty: &mut DirtyMap, st: &mut RowBlitState) {
    // Palette -> RGB565 LUT (rebuilt each call, cheap: 256*3 loads).
    let mut lut = [0u16; 256];
    unsafe {
        let pal = &palx[..];
        for i in 0..256 {
            let r = pal[i * 3] as u16;
            let g = pal[i * 3 + 1] as u16;
            let b = pal[i * 3 + 2] as u16;
            lut[i] = rgb565(r >> 3, g >> 2, b >> 3);
        }

        let pal_sum = palx_checksum();
        // Force a full pass on first frame, palette change, or gameplay
        // re-entry (st.primed reset by the caller).
        let force_all = !st.primed || pal_sum != st.palx_sum;

        if force_all {
            // Letterbox pillars: black (same as blit_engine_frame).
            let bg = rgb565(0, 0, 0).to_le_bytes();
            for y in 0..LCD_HEIGHT {
                let row = y * LCD_WIDTH;
                for px in render[row * 2..(row + X_OFFSET) * 2].chunks_exact_mut(2) {
                    px.copy_from_slice(&bg);
                }
                for px in
                    render[(row + X_OFFSET + VB_W) * 2..(row + LCD_WIDTH) * 2].chunks_exact_mut(2)
                {
                    px.copy_from_slice(&bg);
                }
            }
        }

        let vb = &video_buffer[..];
        let dst = render.as_mut_ptr() as *mut u16;
        for y in 0..VB_H {
            let src = y * VB_W;
            let row = &vb[src..src + VB_W];
            let sum = row_checksum(row);
            if force_all || sum != st.sums[y] {
                let dst_row = y * LCD_WIDTH + X_OFFSET;
                for x in 0..VB_W {
                    let idx = *row.get_unchecked(x) as usize & 0xff;
                    *dst.add(dst_row + x) = lut[idx];
                }
                mark_rect(dirty, X_OFFSET, y, X_OFFSET + VB_W, y + 1);
                st.sums[y] = sum;
            }
        }
        st.palx_sum = pal_sum;
        st.primed = true;
    }
}

// -----------------------------------------------------------------------------
// Diagnostic: RGB565 color bars (content-independent display test)
// -----------------------------------------------------------------------------

/// Fill the panel framebuffer with 8 vertical RGB565 color bars + a white
/// border, completely independent of the engine, palette, menu and DATs.
///
/// This is the cleanest discriminator when the display looks blank: it exercises
/// the FULL display path (PSRAM framebuffer → DMA → LCD_CAM DPI → panel data
/// pins) with content that is guaranteed non-black. If the bars appear, the
/// display pipeline works and the blank screen is a CONTENT problem (palette
/// / assets / menu render). If they stay blank, it is a DISPLAY problem (init
/// / timing / panel enable / sync polarity).
fn render_colorbars(render: &mut [u8]) {
    // 8 bars of 100 px across the 800 px width.
    const BARS: [(u16, u16, u16); 8] = [
        (31, 0, 0),   // red
        (0, 63, 0),   // green
        (0, 0, 31),   // blue
        (31, 63, 31), // cyan
        (31, 0, 31),  // magenta
        (31, 63, 0),  // yellow
        (31, 63, 31), // white
        (0, 0, 0),    // black
    ];
    const BAR_W: usize = LCD_WIDTH / 8; // 100

    for px in render.chunks_exact_mut(2) {
        px.copy_from_slice(&[0xff, 0xff]); // start: white (0xFFFF = white in 565)
    }

    for (i, &(r, g, b)) in BARS.iter().enumerate() {
        let c = rgb565(r, g, b).to_le_bytes();
        let x0 = i * BAR_W;
        for y in 0..LCD_HEIGHT {
            let row = &mut render[(y * LCD_WIDTH + x0) * 2..(y * LCD_WIDTH + x0 + BAR_W) * 2];
            for px in row.chunks_exact_mut(2) {
                px.copy_from_slice(&c);
            }
        }
    }

    // White border (1 px) so the full 800x480 active area is witnessed.
    let white = rgb565(31, 63, 31).to_le_bytes();
    for x in 0..LCD_WIDTH {
        for &y in &[0usize, LCD_HEIGHT - 1] {
            render[(y * LCD_WIDTH + x) * 2..(y * LCD_WIDTH + x) * 2 + 2].copy_from_slice(&white);
        }
    }
    for y in 0..LCD_HEIGHT {
        for &x in &[0usize, LCD_WIDTH - 1] {
            render[(y * LCD_WIDTH + x) * 2..(y * LCD_WIDTH + x) * 2 + 2].copy_from_slice(&white);
        }
    }
}

// -----------------------------------------------------------------------------
// embedded-graphics overlay (DrawTarget over the RGB565 framebuffer).
// Feature-gated ("frame-counter", disabled by default): the on-screen title +
// frame counter is a debug aid. With the feature off none of this compiles and
// the render loop skips draw_overlay (see the gated call site).
// -----------------------------------------------------------------------------

#[cfg(feature = "frame-counter")]
struct FramebufferCanvas<'a> {
    pixels: &'a mut [u8],
}

#[cfg(feature = "frame-counter")]
impl OriginDimensions for FramebufferCanvas<'_> {
    fn size(&self) -> Size {
        Size::new(LCD_WIDTH as u32, LCD_HEIGHT as u32)
    }
}

#[cfg(feature = "frame-counter")]
impl DrawTarget for FramebufferCanvas<'_> {
    type Color = Rgb565;
    type Error = core::convert::Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        for Pixel(point, color) in pixels {
            // Clip pixels outside the framebuffer.
            if point.x < 0
                || point.y < 0
                || point.x >= LCD_WIDTH as i32
                || point.y >= LCD_HEIGHT as i32
            {
                continue;
            }

            let offset = (point.y as usize * LCD_WIDTH + point.x as usize) * 2;
            let bytes = color.into_storage().to_le_bytes();
            self.pixels[offset..offset + 2].copy_from_slice(&bytes);
        }

        Ok(())
    }
}

/// UI overlay drawn with embedded-graphics (the "rest runs via
/// embedded-graphics" layer): title + frame counter. Feature-gated
/// ("frame-counter", disabled by default).
#[cfg(feature = "frame-counter")]
fn draw_overlay(render: &mut [u8], frame: u32) {
    let mut canvas = FramebufferCanvas { pixels: render };

    let character_style = MonoTextStyleBuilder::new()
        .font(&FONT_10X20)
        .text_color(Rgb565::WHITE)
        .background_color(Rgb565::BLACK)
        .build();

    let text_style = TextStyleBuilder::new()
        .alignment(Alignment::Left)
        .baseline(Baseline::Top)
        .build();

    let label = format!("SIRIEL @ ESP32-S31  frame {:05}", frame);

    Text::with_text_style(&label, Point::new(6, 4), character_style, text_style)
        .draw(&mut canvas)
        .unwrap();
}

// -----------------------------------------------------------------------------
// Screenshot dumps (feature "screenshot") — esp_lcd_screenshot protocol
// -----------------------------------------------------------------------------

/// `embedded_io::Write` sink forwarding to THIS app's esp-println console —
/// whatever esp-println's `auto` printer selects (USB-Serial/JTAG under the
/// emulator, UART0 on hardware without a USB host). Deliberately not
/// embedded-screenshot's own `ConsolePrinter`: that would drag in a second
/// esp-println copy (crates.io, no chip feature) beside our git rev.
#[cfg(feature = "screenshot")]
struct ConsoleSink;

#[cfg(feature = "screenshot")]
impl embedded_io::ErrorType for ConsoleSink {
    type Error = core::convert::Infallible;
}

#[cfg(feature = "screenshot")]
impl embedded_io::Write for ConsoleSink {
    fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        esp_println::Printer::write_bytes(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Dump one panel frame (RGB565 LE) as `esp_lcd_screenshot` protocol lines
/// (`FRAMEBUFFER_BEGIN w h RGBL` / `FB_BASE64 …` / `FRAMEBUFFER_END`).
/// Host side: `embedded-screenshot-decoder serial.log --output prefix`.
#[cfg(feature = "screenshot")]
fn dump_screenshot(frame: u32, pixels: &[u8]) {
    let mut sink = ConsoleSink;
    println!("SCREENSHOT begin frame {}", frame);
    let _ = embedded_screenshot::write_framebuffer(
        &mut sink,
        LCD_WIDTH,
        LCD_HEIGHT,
        embedded_screenshot::RGBL,
        pixels,
    );
    println!("SCREENSHOT end frame {}", frame);
}

// -----------------------------------------------------------------------------
// Baked-DAT boot self-test
// -----------------------------------------------------------------------------

/// Prove the data-partition DATs are readable: print each DAT's size and
/// locate the `SIRIEL35` version block in SIRIEL35.DAT (the block that makes
/// the disk "present"). Runs once at boot, after `flash_dat::init`, before the
/// render loop. A MISSING / NOT FOUND here means the data partition was not
/// flashed (run `espbrew flash --data ...`) or the SPI copy failed.
fn dat_self_test() {
    println!("\n=== DAT Self-Test ===");
    println!("BOOT-MARK: dat_self_test start");
    for name in flash_dat::BAKED_DATS {
        match flash_dat::dat_bytes(name) {
            Some(bytes) => {
                println!("dat {}: {} bytes", name, bytes.len());
                // Additional diagnostic: check if data looks valid
                if bytes.len() >= 2 {
                    let record_count = u16::from_le_bytes([bytes[0], bytes[1]]);
                    println!("  record count at offset 0: {}", record_count);
                }
            }
            None => println!("dat {}: MISSING (flash the data partition?)", name),
        }
        println!("BOOT-MARK: dat_self_test iter done: {}", name);
    }
    println!("BOOT-MARK: dat_self_test loop complete");
    if let Some(siriel35) = flash_dat::dat_bytes("SIRIEL35.DAT") {
        println!("\nSearching for SIRIEL35 version block...");
        match flash_dat::find_block(siriel35, "SIRIEL35") {
            Some((start, size)) => {
                println!("  Found at start={} size={}", start, size);
                // Exercise the block *read* path too (load_block), not just
                // the index lookup.
                let mut buf = [0u8; 16];
                let n = flash_dat::load_block(siriel35, "SIRIEL35", &mut buf);
                println!(
                    "SIRIEL35 version block: start={} size={} read={} bytes {:02x?} -> first data disk OK",
                    start,
                    size,
                    n,
                    &buf[..n.min(buf.len())]
                );
            }
            None => println!("SIRIEL35 version block: NOT FOUND"),
        }
    }
    println!("BOOT-MARK: dat_self_test COMPLETE");
}

// -----------------------------------------------------------------------------
// USB keyboard input (embassy task)
// -----------------------------------------------------------------------------
//
// The ESP32-S31 HS USB OTG port (dedicated pins — the board's USB connector,
// no GPIO matrix, so no conflict with the RGB display) is driven by
// embassy-usb-host over esp-hal's usb::otg::embassy_usb_host::Driver adapter.
//
// Flow (mirrors esp-hal's embassy_usb_hid_host_hs example):
//   Usb::new_hs → embassy_usb_host::bus(Driver::new(usb), &BUS_STATE)
//   → wait_for_connection → enumerate → HidHost::new
//   → SET_IDLE(0,0) + SET_PROTOCOL(BOOT) → read loop.
//
// The keyboard is decoded from 8-byte boot-protocol reports (modifiers +
// reserved + 6 keycodes, usage page 0x07). Presses are edge-detected per
// keycode slot so OS auto-repeat does not spam the menu. Mapped actions go
// into KEY_ACTIONS, drained by the render loop through the SAME
// game_menu::menu_step path as UART input.

/// HID usage-page-0x07 key codes we care about.
const HID_ENTER: u8 = 0x28;
const HID_ESCAPE: u8 = 0x29;
const HID_BACKSPACE: u8 = 0x2A;
const HID_SPACE: u8 = 0x2C;
const HID_RIGHT: u8 = 0x4F;
const HID_LEFT: u8 = 0x50;
const HID_DOWN: u8 = 0x51;
const HID_UP: u8 = 0x52;
const HID_KEYPAD_ENTER: u8 = 0x58;

/// Map a HID key code onto a menu action. Up/Down arrows navigate; Left/Right
/// mirror them (vertical menu, console-style). Enter/Space commit, Esc cancels.
///
/// Printable keys (letters a-z, digits 1-9/0) map to `MenuAction::Hotkey(c)`:
/// in the intro menu / level selector a Hotkey is inert (no item matches / the
/// selector ignores it), but in gameplay it feeds the engine's pending-key seam
/// so the password prompt (state 24) can type characters. Backspace maps to
/// `Hotkey(0x08)` (delete a typed char in the password field; inert in menus —
/// Esc is still the cancel key there).
fn hid_key_to_action(key: u8) -> Option<game_menu::MenuAction> {
    match key {
        HID_ESCAPE => Some(game_menu::MenuAction::Esc),
        HID_BACKSPACE => Some(game_menu::MenuAction::Hotkey(0x08)),
        HID_ENTER | HID_KEYPAD_ENTER | HID_SPACE => Some(game_menu::MenuAction::Ok),
        HID_DOWN => Some(game_menu::MenuAction::Down),
        HID_UP => Some(game_menu::MenuAction::Up),
        // Left/Right are now distinct actions: menus/selector navigate them as
        // Up/Down (game_menu::menu_step), while gameplay maps them to the real
        // LEFT (0x4b00) / RIGHT (0x4d00) move keys (menu_action_to_dos_key).
        HID_LEFT => Some(game_menu::MenuAction::Left),
        HID_RIGHT => Some(game_menu::MenuAction::Right),
        // Letters a-z: usage page 0x07 codes 0x04..=0x1D -> 'a' + (key - 0x04).
        0x04..=0x1D => Some(game_menu::MenuAction::Hotkey(b'a' + (key - 0x04))),
        // Digits 1-9: codes 0x1E..=0x26 -> '1' + (key - 0x1E); '0' = 0x27.
        0x1E..=0x26 => Some(game_menu::MenuAction::Hotkey(b'1' + (key - 0x1E))),
        0x27 => Some(game_menu::MenuAction::Hotkey(b'0')),
        _ => None,
    }
}

static BUS_STATE: BusState = BusState::new();

/// Keyboard action queue: USB task → render loop. Depth 8 is plenty for menu
/// input; a full queue just drops the oldest-unread extras (logged).
static KEY_ACTIONS: Channel<CriticalSectionRawMutex, game_menu::MenuAction, 8> = Channel::new();

/// Released direction-key HID codes (boot-protocol keycodes). Gameplay
/// movement is HOLD-TO-MOVE via the engine's klx[] key-state table: a press
/// key-word sets klx[scan]=1 and ONLY a release key-word (scan >= 128) clears
/// it (see get_keyboard / maze_step in siriel-rust engine_cc.rs). The USB task
/// edge-detects arrow-key releases and pushes them here; the render loop turns
/// them into DOS release key-words (0xcb00 etc.) so the avatar STOPS when the
/// key is let go. Without this the last press latches klx[]=1 forever and the
/// character keeps moving after release.
static KEY_RELEASES: Channel<CriticalSectionRawMutex, u8, 8> = Channel::new();

/// Map a menu action to its DOS key word (JXVAR.PAS encoding) for the engine's
/// gameplay input seam (engine_press_key_core). Gameplay uses the full 4-dir
/// movement set from the original (siriel-c engine_cc.c sipka_fake): UP
/// 0x4800, DOWN 0x5000, LEFT 0x4b00, RIGHT 0x4d00; Enter = action, Esc = quit.
fn menu_action_to_dos_key(action: game_menu::MenuAction) -> u16 {
    match action {
        game_menu::MenuAction::Up => 0x4800,    // KB_UP1
        game_menu::MenuAction::Down => 0x5000,  // KB_DOWN1
        game_menu::MenuAction::Left => 0x4b00,  // KB_LEFT (scan 0x4b)
        game_menu::MenuAction::Right => 0x4d00, // KB_RIGHT (scan 0x4d)
        game_menu::MenuAction::Ok => 0x1c0d,    // KB_ENTER
        game_menu::MenuAction::Esc => 0x011b,   // KB_ESC
        game_menu::MenuAction::Hotkey(_) => 0,  // inert
    }
}

/// HID keycode -> DOS key-RELEASE word (scan code + 128 in the high byte).
/// The engine's get_keyboard() clears klx[scan] on these, stopping the
/// hold-to-move avatar. Mirrors siriel-c / GEO.PAS: 0x4b00 press -> 0xcb00
/// release (scan 0x4b+128=0xcb), 0x4d00 -> 0xcd00, 0x4800 -> 0xc800,
/// 0x5000 -> 0xd000.
fn hid_release_to_dos_key(hid: u8) -> u16 {
    match hid {
        HID_LEFT => 0xcb00,  // scan 0x4b + 128 = 0xcb
        HID_RIGHT => 0xcd00, // scan 0x4d + 128 = 0xcd
        HID_UP => 0xc800,    // scan 0x48 + 128 = 0xc8
        HID_DOWN => 0xd000,  // scan 0x50 + 128 = 0xd0
        _ => 0,
    }
}

/// Feed one input action. Three modes, checked in order:
///   * gameplay_active: EVERY action (including ESC) is pushed into the
///     engine's pending-key seam (engine_press_key_core) and consumed by the
///     next engine_step_core(). ESC -> 0x011b sets the engine's
///     quit_pending_flag -> state 13 (the game_menu_quit Yes/No box, same as
///     siriel-c); the render loop keeps blitting engine frames while the
///     engine is in state 13/23/40 (dialog + overlays).
///   * level_active: the SHARED level selector owns input (level_menu::step).
///     A commit with result > 0 arms gameplay (level_menu::arm_gameplay) and
///     switches to gameplay_active; result 0 (BACK/ESC) returns to the menu.
///   * otherwise: the intro menu's menu_step runs; committing on "Game"
///     (result == 1) opens the level selector.
fn feed_action(
    menu: &mut game_menu::MenuState,
    action: game_menu::MenuAction,
    level_active: &mut bool,
    gameplay_active: &mut bool,
) {
    if *gameplay_active {
        // Engine-owned input: all actions (ESC included) go through the
        // pending-key seam. ESC opens the engine's quit-confirm dialog
        // (state 13) exactly like siriel-c; the dialog itself consumes
        // arrows/Enter/ESC to answer Yes (-> level selector) or No (-> resume).
        //
        // Hotkey(c) carries a printable char (password typing, state 24) or
        // 0x08 (backspace). menu_action_to_dos_key returns 0 for Hotkey, so
        // translate here: backspace -> KB_BACK 0x3308, any other char -> the
        // bare char (high byte 0). password_step reads it via engine_last_key()
        // and types/deletes it in the field. During gameplay (state 21) a bare
        // char only latches the unused klx[0] bit (get_keyboard scans the HIGH
        // byte = 0), so typing letters mid-game is harmless.
        match action {
            game_menu::MenuAction::Hotkey(c) => {
                let key: u16 = if c == 0x08 { 0x3308 } else { c as u16 };
                unsafe {
                    engine_cc::engine_press_key_core(key);
                }
            }
            _ => {
                let key = menu_action_to_dos_key(action);
                if key != 0 {
                    unsafe {
                        engine_cc::engine_press_key_core(key);
                    }
                }
            }
        }
        return;
    }
    if *level_active {
        if level_menu::step(action) {
            let r = level_menu::result();
            if r > 0 {
                // A level was picked. Password-protected levels (a '>' marker in
                // [MENO], GAME.INC insert_password) route through the engine's
                // password prompt (state 24) instead of straight to gameplay.
                // level_needs_password sets g_old_level and fills the module's
                // expected (upcased) password; the SHARED game_menu_password
                // module owns the prompt + validation, so the embedded driver
                // only arms the right engine state (24 = password, 21 = play).
                let mut pw: [core::ffi::c_char; 64] = [0 as core::ffi::c_char; 64];
                let needs =
                    unsafe { game_menu_password::level_needs_password(r, pw.as_mut_ptr(), 64) };
                if needs != 0 {
                    println!("LEVEL: level {} is password-protected -> state 24", r);
                    level_menu::arm_password(r);
                } else {
                    println!("LEVEL: committed result={} -> gameplay", r);
                    level_menu::arm_gameplay(r);
                }
                *gameplay_active = true;
                *level_active = false;
            } else {
                // BACK / ESC -> intro menu.
                println!("LEVEL: BACK -> intro menu");
                *level_active = false;
                level_menu::reset();
                menu.screen = game_menu::Screen::Menu;
                menu.ch_sel = 1;
                menu.result = 0;
            }
        }
        return;
    }
    game_menu::menu_step(menu, action);
    // "Game" is intro-menu item 1 -> its commit opens the level selector.
    if menu.screen == game_menu::Screen::Result && menu.result == 1 {
        level_menu::enter();
        *level_active = true;
    }
}

#[embassy_executor::task]
async fn usb_keyboard_task(usb_hs: esp_hal::peripherals::USB_HS<'static>) {
    let usb = Usb::new_hs(usb_hs);
    let (mut bus_ctrl, bus) = embassy_usb_host::bus(UsbHostDriver::new(usb), &BUS_STATE);
    println!("USB: host controller ready, waiting for device");

    loop {
        // Wait for a device to connect (returns immediately if one is present).
        let speed = bus_ctrl.wait_for_connection().await;
        println!("USB: device connected at speed {:?}", speed);

        // Enumerate the device.
        let mut config_buf = [0u8; 256];
        let (enum_info, config_len) = match bus
            .enumerate(BusRoute::Direct(speed), &mut config_buf)
            .await
        {
            Ok(r) => r,
            Err(e) => {
                println!("USB: enumerate failed: {:?}", e);
                continue;
            }
        };
        println!(
            "USB: enumerated VID={:04x} PID={:04x} addr={}",
            enum_info.device_desc.vendor_id,
            enum_info.device_desc.product_id,
            enum_info.device_address
        );

        // Attach the HID class driver.
        let mut hid = match HidHost::new(&bus, &config_buf[..config_len], &enum_info) {
            Ok(h) => h,
            Err(e) => {
                println!("USB: HID init failed: {:?}", e);
                continue;
            }
        };

        // Disable idle repeat (STALL-tolerant: some devices don't support it).
        if let Err(e) = hid.set_idle(0, 0).await {
            println!("USB: SET_IDLE failed (continuing): {:?}", e);
        }
        // Force boot-protocol reports (8 bytes: modifiers + reserved + 6
        // keycodes) so KeyboardReport::parse works regardless of the device's
        // report-protocol layout. Keyboards default to boot protocol anyway;
        // this makes it explicit.
        match hid.set_protocol(PROTOCOL_BOOT).await {
            Ok(()) => println!("USB: HID keyboard ready (boot protocol)"),
            Err(e) => println!("USB: SET_PROTOCOL failed (using device default): {:?}", e),
        }

        // Read loop: decode boot-protocol keyboard reports.
        let mut prev = [0u8; 6]; // previous keycode slots, for edge detection
        let mut buf = [0u8; 64];
        loop {
            match hid.read(&mut buf).await {
                Ok(n) if n >= 8 => {
                    if let Some(report) = KeyboardReport::parse(&buf[..n]) {
                        for i in 0..6 {
                            let key = report.keycodes[i];
                            // Edge detection: fire only on release→press
                            // transitions, so OS auto-repeat does not spam
                            // the menu with repeated actions.
                            if key != 0 && prev[i] == 0 {
                                if let Some(action) = hid_key_to_action(key) {
                                    if KEY_ACTIONS.try_send(action).is_err() {
                                        println!("USB: action queue full, dropping {:?}", action);
                                    }
                                }
                            } else if key == 0 && prev[i] != 0 {
                                // Release edge: only the arrow keys matter —
                                // gameplay is hold-to-move via klx[], which
                                // clears ONLY on a release key-word. Push the
                                // released HID code so the render loop can feed
                                // the engine a DOS release word and stop the
                                // avatar.
                                if matches!(prev[i], HID_LEFT | HID_RIGHT | HID_UP | HID_DOWN) {
                                    let _ = KEY_RELEASES.try_send(prev[i]);
                                }
                            }
                            prev[i] = key;
                        }
                    }
                }
                Ok(_) => {} // short/empty report — ignore
                Err(e) => {
                    println!("USB: read failed: {:?} — re-enumerating", e);
                    break;
                }
            }
        }
        println!("USB: device gone, waiting for next...");
    }
}

// -----------------------------------------------------------------------------
// Application
// -----------------------------------------------------------------------------

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    // Logger FIRST, so esp-hal's PSRAM init messages (detected size, any
    // clock error) reach the serial console instead of being swallowed.
    esp_println::logger::init_logger(log::LevelFilter::Info);

    // CPU clock: korovo reference uses _240MHz; CpuClock::max() is the
    // default here. `diag-cpu-240` switches to the korovo value for the
    // blank-screen A/B (LCD_CAM clock derivation may differ at max clock).
    #[cfg(feature = "diag-cpu-240")]
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::_240MHz));
    #[cfg(not(feature = "diag-cpu-240"))]
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    println!("CPU clock: {} MHz", esp_hal::clock::cpu_clock().as_mhz());

    // Start the embassy executor on TIMG0 (esp_rtos::main's thread-mode
    // executor). esp-hal's Delay uses the systimer, so it does not conflict
    // with this timer group. The USB keyboard task is spawned below; the
    // continuous ring scan-out needs no CPU/interrupts, so it coexists with
    // the executor.
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    // USB HID keyboard task (HS OTG port = dedicated pins on the board's USB
    // connector; no GPIO conflict with the display). Partial move of the
    // USB_HS peripheral out of `peripherals` — everything else stays.
    let usb_hs = peripherals.USB_HS;
    spawner.spawn(usb_keyboard_task(usb_hs).expect("failed to spawn usb_keyboard_task"));

    // Initialize PSRAM. Default config = MHZ_250 timing; the ESP32-S31 PSRAM
    // function clock is the 500 MHz MPLL and 500 % 250 == 0, so the bus clock
    // divides evenly and init succeeds. (Do NOT use MHZ_80 here: 500 % 80 != 0.)
    let psram = Psram::new(peripherals.PSRAM, Default::default());

    // Diagnostics: confirm PSRAM actually mapped before building on it.
    let (psram_start, psram_size) = psram.raw_parts();
    println!(
        "PSRAM mapped: start={:#010X} size={} bytes ({} MB)",
        psram_start as usize,
        psram_size,
        psram_size / 1024 / 1024
    );
    if psram_size == 0 {
        println!("FATAL: PSRAM init failed (mapped size 0) — halting");
        loop {
            core::hint::spin_loop();
        }
    }

    // Engine flat globals live in PSRAM (.siriel.bss, NOLOAD) — zero them
    // before anything reads or writes the engine surface.
    zero_engine_bss();

    // Add the PSRAM heap region STARTING AFTER .siriel_bss — NOT at the PSRAM
    // bottom. The engine's ~2 MB of statics occupy the bottom of PSRAM; if the
    // heap overlapped them (as `psram_allocator!` would), zero_engine_bss()
    // would wipe the heap's own metadata and every allocation would fail
    // (the original "memory allocation of 768063 bytes failed" panic).
    // diag-minimal: reserve the framebuffer at the TOP of PSRAM (exactly like
    // weather-advisor's psram_split) and keep it out of the heap.
    #[cfg(feature = "diag-minimal")]
    let fb_top: &'static mut [u8] = unsafe {
        let fb_start = (psram_start as usize + psram_size - FRAME_BYTES) & !(DMA_ALIGNMENT - 1);
        let bss_end = core::ptr::addr_of!(_siriel_bss_end) as usize;
        assert!(fb_start > bss_end, "PSRAM too small for BSS + framebuffer");
        let heap_start = heap_start_of(bss_end);
        esp_alloc::HEAP.add_region(esp_alloc::HeapRegion::new(
            heap_start as *mut u8,
            fb_start - heap_start,
            esp_alloc::MemoryCapability::External.into(),
        ));
        core::slice::from_raw_parts_mut(fb_start as *mut u8, FRAME_BYTES)
    };
    #[cfg(not(feature = "diag-minimal"))]
    unsafe {
        let heap_start = heap_start_of(core::ptr::addr_of!(_siriel_bss_end) as usize);
        let heap_end = psram_start as usize + psram_size;
        assert!(
            heap_end > heap_start,
            "PSRAM too small for engine BSS + heap"
        );
        esp_alloc::HEAP.add_region(esp_alloc::HeapRegion::new(
            heap_start as *mut u8,
            heap_end - heap_start,
            esp_alloc::MemoryCapability::External.into(),
        ));
    }
    println!("Heap ready: {} bytes free", esp_alloc::HEAP.free());

    // Stream the game DATs out of the flash DATA partition (0x400000) into
    // PSRAM. The partition is not cache-MMU mapped (the 2nd-stage bootloader
    // maps only the app's DROM/IROM segments), so this reads it over SPI with
    // esp_hal::flash::Flash::read — a #[ram] ROM wrapper whose cache-suspend is
    // safe for XIP code. Done after the PSRAM heap is up (the destinations are
    // heap-allocated) and before any DAT access. The data partition is flashed
    // ONCE (espbrew flash --data ...); firmware iterations never touch it.
    match esp_hal::flash::Flash::new(peripherals.FLASH, Default::default()) {
        Ok(mut flash) => match flash_dat::init(&mut flash) {
            Ok(()) => println!("data partition: DATs copied to PSRAM"),
            Err(e) => println!("WARNING: data partition load failed: {:?}", e),
        },
        Err(e) => println!("WARNING: flash init failed: {:?} — DATs unavailable", e),
    }

    // Verify the data-partition DATs are readable before the render loop.
    dat_self_test();
    println!("BOOT-MARK: after dat_self_test");
    embassy_time::Timer::after_millis(200).await;
    println!("BOOT-MARK: T1 fired (timer works), calling load_assets");

    // Load the REAL game assets (PALETA palette + FMOD font) EARLY — before
    // the DPI/UART init — so the "menu assets: …" + palette-value status line
    // lands in the CLEAN region of the boot log. On hardware the console
    // output after DPI init gets garbled, which used
    // to hide whether the palette actually loaded. A black-but-working panel
    // is indistinguishable from a dead one if the palette is all-zero, so
    // this line is the content-path witness.
    if !game_menu::load_assets() {
        println!("WARNING: menu assets (PALETA/FMOD) failed to load");
    }
    println!("BOOT-MARK: after load_assets");
    embassy_time::Timer::after_millis(200).await;

    // The menu's animated selection indicator is the PANAK avatar, drawn from
    // the engine's ar[] (long_panak) table. That table is loaded by
    // level_menu::boot() -> cc_load_pohyby (the GZAL character sheet from
    // MAIN.DAT) below — no separate sprite-sheet decode is needed here.
    println!("BOOT-MARK: after load_assets (avatar = engine ar[] via cc_load_pohyby)");
    embassy_time::Timer::after_millis(200).await;

    // Engine-data boot for the SHARED level selector (the second menu): font
    // metrics, DAT registry (no_std datx seam), g_levely via load235, GLIST
    // frame tiles. Logs the level count + names as the witness.
    level_menu::boot();
    println!("BOOT-MARK: after level_menu::boot");
    embassy_time::Timer::after_millis(200).await;

    let delay = Delay::new();

    // Panel power/enable pin (korovo board: GPIO38, active high).
    // diag-minimal: never touch GPIO38 — weather-advisor (proven working)
    // leaves the pin completely alone.
    #[cfg(not(feature = "diag-minimal"))]
    let mut lcd_disp = Output::new(peripherals.GPIO38, Level::Low, OutputConfig::default());
    #[cfg(feature = "diag-minimal")]
    let mut lcd_disp = NoDisp;
    delay.delay_millis(100);

    // One 64-byte-aligned RGB565 framebuffer in PSRAM for DMA scanout.
    // diag-minimal: the framebuffer reserved at the TOP of PSRAM (above),
    // exactly like weather-advisor's psram_split; otherwise heap-allocated.
    #[cfg(feature = "diag-minimal")]
    let pixels = DmaAlignedMut::new(fb_top).expect("Framebuffer is not DMA-aligned");
    #[cfg(not(feature = "diag-minimal"))]
    let pixels = allocate_framebuffer();
    println!("Framebuffer address: {:#010X}", pixels.as_ptr() as usize);
    println!("Framebuffer bytes: {}", FRAME_BYTES);

    // The framebuffer is the continuous scan-out buffer: a descriptor ring
    // (RING_DESCRIPTORS) loops over it forever. Keep the raw pointer for the
    // render loop's per-frame copies; DmaAlignedMut itself is no longer needed
    // (no DmaTxBuf — the ring replaces it).
    let mut pixels = pixels;
    let fb_ptr: *mut u8 = pixels.as_mut_ptr();
    drop(pixels);

    // -------------------------------------------------------------------------
    // Configure the display (LCD_CAM DPI, 800x480 RGB565 — korovo pattern).
    // -------------------------------------------------------------------------

    let lcd_cam = LcdCam::new(peripherals.LCD_CAM);

    let config = Config::default()
        .with_frequency(Rate::from_mhz(PIXEL_CLOCK_MHZ))
        .with_clock_mode(ClockMode {
            polarity: Polarity::IdleLow,
            // Phase::ShiftLow = data shifted on the FALLING PCLK edge,
            // matching the ESP-IDF BSP's `pclk_active_neg = true` and
            // weather-advisor's panel_config ("data shifted on the falling
            // edge"). The old ShiftHigh sampled data on the wrong edge.
            phase: Phase::ShiftLow,
        })
        .with_format(Format {
            enable_2byte_mode: true,
            ..Default::default()
        })
        .with_timing(FrameTiming {
            horizontal_active_width: LCD_WIDTH,
            horizontal_total_width: HSYNC_WIDTH + H_BACK_PORCH + LCD_WIDTH + H_FRONT_PORCH,
            horizontal_blank_front_porch: HSYNC_WIDTH + H_BACK_PORCH,

            vertical_active_height: LCD_HEIGHT,
            vertical_total_height: VSYNC_WIDTH + V_BACK_PORCH + LCD_HEIGHT + V_FRONT_PORCH,
            vertical_blank_front_porch: VSYNC_WIDTH + V_BACK_PORCH,

            hsync_width: HSYNC_WIDTH,
            vsync_width: VSYNC_WIDTH,
            hsync_position: 0,
        })
        .with_vsync_idle_level(Level::High)
        .with_hsync_idle_level(Level::High)
        .with_de_idle_level(Level::Low)
        .with_disable_black_region(false);

    // diag-minimal: DMA_AXI_CH0, exactly like weather-advisor's Display::new.
    #[cfg(feature = "diag-minimal")]
    let dma_channel = peripherals.DMA_AXI_CH0;
    #[cfg(not(feature = "diag-minimal"))]
    let dma_channel = peripherals.DMA_AXI_CH2;

    let dpi = Dpi::new(lcd_cam.lcd, dma_channel, config)
        .expect("Failed to configure RGB/DPI")
        .with_vsync(peripherals.GPIO45)
        .with_hsync(peripherals.GPIO44)
        .with_de(peripherals.GPIO43)
        .with_pclk(peripherals.GPIO40)
        // Blue
        .with_data0(peripherals.GPIO8)
        .with_data1(peripherals.GPIO9)
        .with_data2(peripherals.GPIO10)
        .with_data3(peripherals.GPIO11)
        .with_data4(peripherals.GPIO12)
        // Green
        .with_data5(peripherals.GPIO13)
        .with_data6(peripherals.GPIO14)
        .with_data7(peripherals.GPIO15)
        .with_data8(peripherals.GPIO16)
        .with_data9(peripherals.GPIO17)
        .with_data10(peripherals.GPIO18)
        // Red
        .with_data11(peripherals.GPIO19)
        .with_data12(peripherals.GPIO33)
        .with_data13(peripherals.GPIO34)
        .with_data14(peripherals.GPIO35)
        .with_data15(peripherals.GPIO36);

    // ---- Continuous scan-out (started ONCE, runs forever) ------------------
    // A bare RGB panel has no frame memory: it displays whatever LCD_CAM
    // clocks out at this instant, so the DMA stream must NEVER stop. The
    // descriptor ring loops over the framebuffer and `next_frame_en`
    // refreshes the panel ~35 Hz with zero CPU involvement.
    //
    // CRITICAL: the transfer handle must stay alive for the whole program.
    // `DpiTransfer::drop()` calls `stop_peripherals()` (clears lcd_start,
    // stops the DMA) and dropping the Dpi releases the LCD clock-tree
    // reference — the panel instantly loses sync and goes dark. (An earlier
    // blank-screen incident traced to this drop trap; the 2026-12-11 one was
    // a corrupt app image.)
    let ring = RingFrameBuf::new(RING_DESCRIPTORS.take().get_mut().unsize(), fb_ptr);
    let _scanout = match dpi.send(true, ring) {
        Ok(transfer) => transfer,
        Err((e, _d, _b)) => {
            println!("FATAL: dpi.send error: {:?}", e);
            dump_lcd_regs("send-fail");
            loop {
                core::hint::spin_loop();
            }
        }
    };
    lcd_disp.set_high();
    println!("SCANOUT: continuous ring scan-out running (next_frame_en)");

    // (Assets were loaded early, right after dat_self_test(), so their status
    // line lands in the clean region of the boot log.)

    // (The UART0 RX driver for menu input is created inside render_loop.)

    // -------------------------------------------------------------------------
    // Render loop: runs INLINE as the main embassy task on core 0, paced by
    // embassy Timer (yields to the executor, so the USB keyboard task keeps
    // running at full rate). The continuous ring scan-out is pure DMA (zero
    // CPU), so it coexists with the executor.
    //
    // Stability: the render loop publishes ONLY dirty 64-byte chunks into the
    // scan-out framebuffer (see publish_dirty) and skips the content re-render
    // while the menu is static. The old full 768 KB copy+writeback per frame
    // competed with the scan-out DMA for PSRAM bandwidth (weather-advisor:
    // PSRAM "has little headroom") and rolled the panel once the USB host
    // interrupts joined the bus load.
    //
    // NOTE on dual-core (tried 2026-12-10, reverted): the user suggested
    // pinning the render loop to core 1. esp_rtos::start_second_core boots
    // core 1 (clocks + reset release only), but the FIRST PSRAM store from
    // core 1 faults ("Store/AMO access fault", mtval = framebuffer address) —
    // at this esp-hal rev the app core has no PSRAM/cache path set up, and
    // the engine's ~2 MB statics + framebuffer + heap all live in PSRAM.
    // Dual-core is only viable once esp-hal grows app-core PSRAM setup (or
    // the render loop's data moves to internal RAM).
    // -------------------------------------------------------------------------
    render_loop(fb_ptr, peripherals.UART0, peripherals.GPIO59, delay).await
}

// -----------------------------------------------------------------------------
// Render loop
// -----------------------------------------------------------------------------

/// The menu render/publish loop (main task, core 0). Publishes ONLY dirty
/// 64-byte chunks into the continuous scan-out framebuffer (see the
/// dirty-chunk section) and skips the content re-render entirely while the
/// menu is static — keeping the PSRAM write traffic far inside the scan-out's
/// bandwidth budget.
async fn render_loop(
    fb_ptr: *mut u8,
    uart0: esp_hal::peripherals::UART0<'static>,
    gpio59: esp_hal::peripherals::GPIO59<'static>,
    delay: Delay,
) -> ! {
    // SAFETY: fb_ptr points at the FRAME_BYTES scan-out framebuffer for the
    // whole program; the DMA only reads it, so concurrent CPU writes can at
    // worst tear one frame.
    let fb = unsafe { core::slice::from_raw_parts_mut(fb_ptr, FRAME_BYTES) };

    // Intro-menu state (Game / Info + Help / Hi-scores / Quit).
    let mut menu = game_menu::menu_init();

    // UART menu input: UART0 RX = GPIO59 (korovo U0RXD). esp_println writes
    // the console straight to the UART FIFO registers (TX), so an RX-only
    // driver at the same baud coexists with it. Under esp-emu, `--inject`
    // feeds UART0 RX (console output goes to USB-Serial/JTAG, leaving UART0
    // free); on hardware the USB-UART bridge gives full-duplex UART0 (type in
    // a serial terminal to navigate). The standalone hardware input is the
    // Korvo function buttons (GPIO42 ADC) — future work.
    let mut uart_rx = esp_hal::uart::Uart::new(uart0, esp_hal::uart::Config::default())
        .expect("UART0 init failed")
        .with_rx(gpio59);
    let mut rx_buf = [0u8; 32];
    // Trigger marker for esp-emu `--inject-on`: printed AFTER the UART RX
    // driver is up, so an injection fired on it is not lost to a FIFO reset.
    println!("MENU READY");

    // Software framebuffer: only the CPU renders into this allocation.
    let mut render_buffer = vec![0u8; FRAME_BYTES].into_boxed_slice();

    // Dirty-chunk map + content-change flag (weather-advisor pattern): only
    // chunks that actually changed are copied + written back into the
    // scan-out framebuffer each frame.
    let mut dirty: DirtyMap = [0u64; DIRTY_WORDS];
    let mut content_dirty = true;

    let mut frame: u32 = 0;

    // PERF instrumentation: running sum/count of the per-frame display
    // workload (engine step + blit + overlay + publish). Reported every
    // PERF_REPORT_EVERY frames so we can see whether we are pace-bound or
    // workload-bound and tune RENDER_PACE_MS accordingly.
    let mut work_sum_us: u64 = 0;
    let mut work_count: u32 = 0;

    // Partial-redraw state: per-row checksums of video_buffer so the blit
    // only expands + publishes rows that actually changed (the level tiles
    // and bottom HUD are mostly static during gameplay).
    let mut row_blit = RowBlitState::new();
    let mut gameplay_was_active = false;

    // Animated selection indicator state: the clean background under the
    // 16x16 sprite (cached per content change), the current walk frame, and
    // the tick counter that advances it. See the IND_* constants above.
    let mut indicator_bg = [0u8; IND_BYTES];
    let mut indicator_valid = false;
    let mut anim_frame: usize = 0;
    let mut tick: u32 = 0;

    // Level-selector mode: true while the SHARED select_level state machine
    // owns video_buffer (the render loop skips menu_render and blits the
    // selector's paint). Entered when the intro menu commits on "Game"
    // (result == 1); left when the selector commits (any result -> back to
    // the intro menu). See level_menu.rs.
    let mut level_active = false;

    // Gameplay mode: true while the ENGINE's state-21 run loop owns
    // video_buffer. The render loop steps the engine (engine_step_core ->
    // load level map + cc_hra_step + draw_state(21)) and blits its indexed
    // surface every frame, skipping menu_render + the menu indicator. Entered
    // when the level selector commits on a level (result > 0); left on ESC or
    // when the engine leaves state 21 (win / quit / game-over). See
    // level_menu::arm_gameplay
    let mut gameplay_active = false;

    // ---- DIAGNOSTIC (display debug) ----------------------------------------
    // Diagnostic mode: render ONE frame, publish it into the continuous
    // scan-out, then idle. The panel refreshes ~35 Hz from the same buffer.
    if cfg!(any(
        feature = "static-frame-diag",
        feature = "diag-colorbars"
    )) {
        // Content selection: the color-bar diagnostic bypasses the engine /
        // palette / menu entirely (pure RGB565 bars), isolating the display
        // path. Otherwise render the real menu frame through the engine.
        if cfg!(feature = "diag-colorbars") {
            render_colorbars(&mut render_buffer);
        } else {
            unsafe {
                game_menu::menu_render(&mut video_buffer, &menu);
            }
            blit_engine_frame(&mut render_buffer);
            #[cfg(feature = "frame-counter")]
            draw_overlay(&mut render_buffer, 0);
        }
        // Publish the whole frame (everything is dirty on the first frame).
        // The scan-out itself was started once, before this block, and its
        // transfer handle is kept alive in `_scanout` for the whole program —
        // dropping it would stop the panel.
        mark_all(&mut dirty);
        publish_dirty(fb, &render_buffer, &mut dirty);
        println!(
            "DIAG: {} frame published into continuous scanout",
            if cfg!(feature = "diag-colorbars") {
                "colorbar"
            } else {
                "static"
            }
        );
        dump_lcd_regs("t0");
        loop {
            delay.delay_millis(500);
            println!("DIAG: alive frame {}", frame);
            frame = frame.wrapping_add(1);
            // Register evidence: out_dscr should ADVANCE between samples (DMA
            // ring moving) and int_st should show VSYNC events (LCD_CAM
            // emitting timing). Two samples 500 ms apart (~17 frames each).
            if frame % 2 == 0 {
                dump_lcd_regs("loop");
            }
        }
    }

    // Menu self-test (feature "menu-demo"): a scripted sequence of menu actions
    // applied one per loop iteration, driving the SAME menu_step /
    // uart_byte_to_action path as real UART input. Demonstrates navigation
    // (Up/Down), commit (Ok) and cancel (Esc) end-to-end on esp-emu, where the
    // emulator does not deliver injected bytes to the S31 UART0 RX FIFO. Each
    // state is logged here and (with "screenshot") captured as a frame.
    #[cfg(feature = "menu-demo")]
    const DEMO_SEQUENCE: &[game_menu::MenuAction] = &[
        game_menu::MenuAction::Down, // sel 1 -> 2 (Info + Help)
        game_menu::MenuAction::Up,   // sel 2 -> 1 (back to Game)
        game_menu::MenuAction::Down, // sel 1 -> 2
        game_menu::MenuAction::Ok,   // commit -> RESULT (result = 2)
        game_menu::MenuAction::Esc,  // cancel -> back to MENU
    ];
    #[cfg(feature = "menu-demo")]
    let mut demo_step: usize = 0;

    loop {
        // 0. drain the USB keyboard action queue (fed by usb_keyboard_task).
        //    Same menu_step path as UART input — arrows/Enter/Esc/Space
        //    navigate the intro menu exactly like the serial console does.
        //    While level_active, actions drive the SHARED level selector
        //    instead (DOS key-words via the engine's g_step_key seam ->
        //    select_level_step).
        let mut input = false;
        while let Ok(action) = KEY_ACTIONS.receiver().try_receive() {
            feed_action(&mut menu, action, &mut level_active, &mut gameplay_active);
            println!(
                "KEY: action={:?} sel={} screen={} level={}",
                action,
                menu.ch_sel,
                menu.screen_name(),
                level_active
            );
            input = true;
        }

        // 0b. drain direction-key RELEASES. Gameplay movement is hold-to-move
        // (the engine's klx[] key-state table): a release must feed the engine
        // a DOS release key-word (scan >= 128) so get_keyboard() clears
        // klx[scan] and the avatar STOPS. Without this the last press latches
        // klx[]=1 and the character keeps moving after the key is released.
        // Only meaningful during gameplay (menus/selector use discrete nav).
        while let Ok(hid) = KEY_RELEASES.receiver().try_receive() {
            if gameplay_active {
                let rel = hid_release_to_dos_key(hid);
                if rel != 0 {
                    unsafe {
                        engine_cc::engine_press_key_core(rel);
                    }
                }
            }
        }

        // 1. poll UART menu input -> menu actions. Each committed state change
        //    re-renders + dumps a screenshot, so a scripted `--inject` run
        //    captures the menu, the navigation, and the commit as separate
        //    frames.
        {
            let res = uart_rx.read_buffered(&mut rx_buf);
            let n = res.unwrap_or(0);
            if let Err(e) = res {
                println!("UART read err: {:?}", e);
            }
            if n > 0 {
                println!("UART got {} bytes: {:02x?}", n, &rx_buf[..n]);
            }
            for i in 0..n {
                if let Some(action) = game_menu::uart_byte_to_action(rx_buf[i]) {
                    feed_action(&mut menu, action, &mut level_active, &mut gameplay_active);
                    println!(
                        "MENU: action={:?} sel={} screen={} level={}",
                        action,
                        menu.ch_sel,
                        menu.screen_name(),
                        level_active
                    );
                    input = true;
                    #[cfg(feature = "screenshot")]
                    {
                        unsafe {
                            game_menu::menu_render(&mut video_buffer, &menu);
                        }
                        blit_engine_frame(&mut render_buffer);
                        #[cfg(feature = "frame-counter")]
                        draw_overlay(&mut render_buffer, frame);
                        dump_screenshot(frame, &render_buffer);
                    }
                }
            }
        }
        if input {
            content_dirty = true;
        }

        // Advance the avatar animation frame (the indicator cycles the 36
        // ar[] panak cells, GAME.INC `poloha` 0..35). Only the small indicator
        // rect is republished, so this stays cheap regardless of tick rate.
        tick = tick.wrapping_add(1);
        if tick % ANIM_TICKS == 0 {
            anim_frame = (anim_frame + 1) % sprites::WALK_FRAMES;
        }

        // PERF: start the frame-workload clock. Everything from here through
        // publish_dirty (engine step + blit + indicator + overlay + publish)
        // is the per-frame display workload we want to keep under the pace.
        let t_work = embassy_time::Instant::now();

        // 2+3. render the menu content ONLY when it changed. The menu is
        // mostly static; re-rendering + re-blitting 640x480 every frame was
        // wasted CPU + PSRAM traffic competing with the scan-out.

        // Partial-redraw reset: on a gameplay false->true transition the
        // render_buffer may hold stale menu/selector pixels, so force a full
        // blit pass (all rows + pillars) once.
        if gameplay_active && !gameplay_was_active {
            row_blit.primed = false;
        }
        gameplay_was_active = gameplay_active;

        if gameplay_active {
            // The ENGINE's run loop owns video_buffer: step it (load the
            // level map + cc_hra_step + draw_state(21) on the first frames,
            // then gameplay animation) and blit its indexed surface EVERY
            // frame (the game animates, so this is not content-dirty gated).
            // Skip menu_render + the menu indicator.
            //
            // Engine-owned states keep the screen: 21 gameplay, 13 quit
            // confirm (the ESC Yes/No box, game_menu_quit), 23 inventory /
            // pause overlay, 40 help, 22 level-complete congratulation
            // (acc_paint/acc_step: Enter/Space/Esc dismisses), 30 briefing
            // (objective dialog, auto-enters the next level's gameplay),
            // 20 game-over dialog, 24 password prompt (password_init/step for
            // a '>'-marked level: type + Enter/Esc; correct -> 30 -> 21, wrong
            // -> 12 = re-enter the embedded selector). The next-level
            // transition is ENGINE-owned:
            // state 22 -> g_old_level++ -> load next level map -> state 30 ->
            // state 21 (same as siriel-c / SI35.PAS). State 12 = the quit
            // dialog's "Yes" asked for the level selector -> hand off to the
            // EMBEDDED selector (the engine's own state-12 selector is
            // bypassed, same as the initial Game entry). Anything else
            // (10 ending / game-over exit, unknown) -> hand-rolled menu.
            unsafe {
                engine_cc::engine_step_core();
            }
            let st = unsafe { engine_cc::engine_state_core() };
            match st {
                20 | 21 | 22 | 24 | 30 | 13 | 23 | 40 => {
                    // Partial redraw: expand + publish only the rows whose
                    // video_buffer checksum changed (most of the screen —
                    // level tiles + bottom HUD — is static during gameplay).
                    blit_engine_frame_dirty(&mut render_buffer, &mut dirty, &mut row_blit);
                    indicator_valid = false; // no menu indicator during gameplay
                }
                12 => {
                    // Back to the level selector: either the quit dialog's "Yes"
                    // or a WRONG password (state 24 -> 12). Re-enter the
                    // embedded selector in both cases.
                    gameplay_active = false;
                    level_menu::reset();
                    level_menu::enter();
                    level_active = true;
                    menu.screen = game_menu::Screen::Menu;
                    menu.ch_sel = 1;
                    menu.result = 0;
                    content_dirty = true;
                    println!("GAMEPLAY: quit confirmed -> level selector");
                }
                _ => {
                    // Level won / game-over / unknown state -> intro menu.
                    gameplay_active = false;
                    menu.screen = game_menu::Screen::Menu;
                    menu.ch_sel = 1;
                    menu.result = 0;
                    content_dirty = true;
                    println!("GAMEPLAY: engine left gameplay (st={}) -> menu", st);
                }
            }
        } else if content_dirty {
            // While the level selector is active it owns video_buffer
            // (select_level_init/step paint it); skip the intro-menu render.
            if !level_active {
                unsafe {
                    game_menu::menu_render(&mut video_buffer, &menu);
                }
            }
            blit_engine_frame(&mut render_buffer);
            if frame == 0 {
                // First publish: the whole frame (including the letterbox
                // pillars, which blit fills with dark gray) — the framebuffer
                // starts zeroed, so everything must go out once.
                mark_all(&mut dirty);
            } else {
                mark_rect(&mut dirty, X_OFFSET, 0, X_OFFSET + VB_W, VB_H);
            }
            content_dirty = false;

            // Cache the CLEAN background under the indicator (the blit just
            // drew the menu without the sprite). Re-cached on every content
            // change, so it always matches the current selection position.
            //
            // The indicator belongs to the INTRO MENU only. Gate it off while
            // the level selector or gameplay owns the screen: the quit /
            // wrong-password `12 =>` arm sets menu.screen = Menu (so
            // indicator_pos() would return Some) while level_active is true —
            // without this gate the avatar sprite got drawn OVER the level
            // selector ("forgotten item" bug).
            let menu_only = !level_active && !gameplay_active;
            match menu.indicator_pos() {
                Some((ix, iy)) if ix >= 0 && iy >= 0 && menu_only => {
                    let off = (iy as usize * LCD_WIDTH + (X_OFFSET + ix as usize)) * 2;
                    if off + IND_BYTES <= render_buffer.len() {
                        indicator_bg.copy_from_slice(&render_buffer[off..off + IND_BYTES]);
                        indicator_valid = true;
                    } else {
                        indicator_valid = false;
                    }
                }
                _ => indicator_valid = false,
            }
        }

        // 2b. animated selection indicator: restore the cached clean
        // background under the sprite (kills ghosting from the previous walk
        // frame's transparent pixels), draw the current frame, and mark ONLY
        // the 16x16 rect dirty — no full re-publish.
        if indicator_valid {
            if let Some((ix, iy)) = menu.indicator_pos() {
                let rx = X_OFFSET + ix as usize;
                let ry = iy as usize;
                let off = (ry * LCD_WIDTH + rx) * 2;
                if off + IND_BYTES <= render_buffer.len() {
                    render_buffer[off..off + IND_BYTES].copy_from_slice(&indicator_bg);
                    sprites::draw_anim_cell_rgb565(
                        &mut render_buffer,
                        LCD_WIDTH,
                        anim_frame,
                        rx,
                        ry,
                        13, // ar[]/putseg2 transparent background (engine col 13)
                    );
                    mark_rect(&mut dirty, rx, ry, rx + IND_W, ry + IND_H);
                }
            }
        }

        // 3a. embedded-graphics UI overlay (title + on-screen frame counter)
        // — a debug aid. Feature-gated ("frame-counter") and DISABLED by
        // default per user request; when off nothing is drawn here and the
        // region is not marked dirty (the `frame` counter itself still runs
        // for the PERF log / screenshots).
        #[cfg(feature = "frame-counter")]
        {
            draw_overlay(&mut render_buffer, frame);
            mark_rect(&mut dirty, 0, 0, OVERLAY_DIRTY_W, OVERLAY_DIRTY_H);
        }

        // 3b. screenshot: the initial frame, plus (feature "menu-demo") every
        //     self-test state so navigation + commit are each captured.
        #[cfg(feature = "screenshot")]
        {
            #[cfg(feature = "menu-demo")]
            let capture = frame == 0 || frame <= DEMO_SEQUENCE.len() as u32;
            #[cfg(not(feature = "menu-demo"))]
            let capture = frame == 0;
            if capture {
                dump_screenshot(frame, &render_buffer);
            }
        }

        // 4. publish ONLY the dirty chunks into the continuous scan-out
        // buffer (copy + cache writeback per 64-byte chunk). The DMA ring is
        // scanning the buffer out ~35 Hz; a changed chunk shows up on the
        // next pass (one frame of tearing at worst). NEVER stop/restart the
        // transfer and never drop `_scanout` — that kills the panel.
        publish_dirty(fb, &render_buffer, &mut dirty);

        // PERF: accumulate the frame workload (engine step + blit + overlay +
        // publish). Reported every PERF_REPORT_EVERY frames below.
        work_sum_us += t_work.elapsed().as_micros();
        work_count += 1;

        // Menu self-test (feature "menu-demo"): apply the next scripted action
        // now, so the FOLLOWING iteration renders + screenshots the resulting
        // state. Same menu_step path real UART input drives.
        #[cfg(feature = "menu-demo")]
        if demo_step < DEMO_SEQUENCE.len() {
            let action = DEMO_SEQUENCE[demo_step];
            demo_step += 1;
            game_menu::menu_step(&mut menu, action);
            content_dirty = true;
            println!(
                "MENU-DEMO: action={:?} sel={} screen={}",
                action,
                menu.ch_sel,
                menu.screen_name()
            );
        }

        frame = frame.wrapping_add(1);

        // Heartbeat: proves the render loop is alive and publishing frames
        // into the continuous scan-out buffer.
        if frame % 20 == 0 {
            println!("LOOP: frame {} published to scanout", frame);
        }

        // PERF: report the averaged frame workload. If avg_work_ms is well
        // under RENDER_PACE_MS we are pace-bound (lower the pace to gain fps);
        // if it is at/over the pace we are workload-bound (cut draw cost).
        if frame % PERF_REPORT_EVERY == 0 && work_count > 0 {
            let avg_us = work_sum_us / work_count as u64;
            println!(
                "PERF: avg frame work {} us (~{} ms) over {} frames (pace {} ms)",
                avg_us,
                avg_us / 1000,
                work_count,
                RENDER_PACE_MS
            );
            work_sum_us = 0;
            work_count = 0;
        }

        // Pace the render loop. embassy Timer — yields to the executor, so the
        // USB keyboard task keeps running at full rate. The engine steps ONCE
        // per render frame, so this pace IS the game speed. The delay is a
        // MINIMUM — if the frame workload (engine step + blit + publish) is
        // heavier than the pace, frames are workload-bound and this costs
        // nothing; if lighter, we gain fps. See the PERF log lines above.
        embassy_time::Timer::after_millis(RENDER_PACE_MS).await;
    }
}
