// window.rs — Raylib *windowed* driver for the 100% C ref lib.
//
// This is the graphics/visual half of the wrap-unsafe experiment. The engine
// is STILL all C (engine.c + flic + load235 + …); this driver only:
//
//   * opens a Raylib window,
//   * polls the keyboard and feeds DOS key words into the engine,
//   * ticks siriel_step() (clock, then step — same proven order as
//     siriel_window.c),
//   * uploads the C framebuffer every frame and blits it.
//
// So the *behaviour* is produced by C; only the window/input/render layer is
// Rust. That is exactly the "wrap C in Rust, keep the engine untouched"
// approach — swap this driver for a headless one (see main.rs) and you get
// PPM dumps instead of a window, identical engine behaviour.
//
// Run it from the data dir (the engine reads MAIN.DAT / SIRIEL35.DAT by
// relative name) — the driver chdir's there automatically.
//
// GATED: this whole file is only compiled when the `raylib` feature is on.
// `required-features = ["raylib"]` on the `siriel-window` bin in Cargo.toml
// already prevents cargo from invoking the compiler for it otherwise; the
// `#![cfg(...)]` below is belt-and-suspenders so the Raylib FFI surface can
// never be pulled into a non-raylib build.

#![cfg(feature = "raylib")]

use std::env;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_void};
use std::path::PathBuf;
use std::time::Duration;

mod ffi;
mod modules;

use ffi::*;

// ---------------------------------------------------------------------------
// Raylib FFI (subset we use). Values mirror third-party/raylib/src/raylib.h.
// ---------------------------------------------------------------------------
extern "C" {
    pub fn InitWindow(width: c_int, height: c_int, title: *const c_char);
    pub fn WindowShouldClose() -> bool;
    pub fn CloseWindow();
    pub fn SetExitKey(key: c_int);
    pub fn SetWindowMinSize(width: c_int, height: c_int);
    pub fn SetTargetFPS(fps: c_int);
    pub fn GetKeyPressed() -> c_int;
    pub fn GetCharPressed() -> c_int;
    pub fn IsKeyReleased(key: c_int) -> bool;
    pub fn LoadTextureFromImage(img: Image) -> Texture;
    pub fn UnloadTexture(tex: Texture);
    pub fn UpdateTexture(tex: Texture, pixels: *const c_void);
    pub fn BeginDrawing();
    pub fn EndDrawing();
    pub fn ClearBackground(color: Color);
    pub fn DrawTexture(tex: Texture, x: c_int, y: c_int, tint: Color);
    // Scale the 640x480 framebuffer into a larger window rect (driver-only
    // readability boost; the engine output is unchanged). NEAREST keeps the
    // pixel font crisp. See SIRIEL_SCALE below.
    pub fn DrawTexturePro(
        tex: Texture,
        srcrec: Rectangle,
        dstrec: Rectangle,
        origin: Vector2,
        rotation: f32,
        tint: Color,
    );
    pub fn SetTextureFilter(tex: Texture, filter: c_int);
    pub fn DrawText(text: *const c_char, x: c_int, y: c_int, font_size: c_int, tint: Color);
}

// Raylib enum values we reference directly.
//   PIXELFORMAT_UNCOMPRESSED_GRAYSCALE  = 1  (accidentally used before ->
//                                            24-bit FB read as 1bpp = gray
//                                            dots spread apart)
//   PIXELFORMAT_UNCOMPRESSED_R8G8B8     = 4  (the Siriel framebuffer is 24-bit)
const KEY_NULL: c_int = -1;
const PF_R8G8B8: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy)]
struct Color {
    r: u8,
    g: u8,
    b: u8,
    a: u8,
}

impl Color {
    const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b, a: 255 }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Texture {
    id: u32,
    width: u32,
    height: u32,
    format: u32,
    mipmaps: u32,
}

#[repr(C)]
struct Image {
    data: *mut c_void,
    width: u32,
    height: u32,
    // NOTE: field ORDER matters — raylib's Image is {data, width, height,
    // mipmaps, format}. The old code had `format` and `mipmaps` swapped, so
    // raylib read our format=4 (R8G8B8) as mipmaps and our mipmaps=1 as the
    // format -> uploaded the 24-bit framebuffer as 1bpp GRAYSCALE. That was the
    // lingering "dots where text should be" bug: the PPM dump (which reads the
    // engine framebuffer directly) looked correct, but the WINDOW texture was
    // grayscale. Keep mipmaps BEFORE format.
    mipmaps: u32,
    format: u32,
}

// Raylib Rectangle / Vector2 — layout mirrors third-party/raylib/src/raylib.h.
// Used only by DrawTexturePro() to scale the framebuffer up for readability.
#[repr(C)]
struct Rectangle {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[repr(C)]
struct Vector2 {
    x: f32,
    y: f32,
}

// Raylib texture filter we use: POINT = NEAREST = crisp pixels (no blur).
const TEXTURE_FILTER_POINT: c_int = 0;

// ---------------------------------------------------------------------------
// Keyboard: map Raylib KEY_* codes to Siriel's DOS key words
// (scan << 8 | ascii), mirroring siriel_window.c dos_key_word /
// dos_release_word / dos_word_for_char. The engine's JxGRAF menu matcher
// expects exactly these words.
// ---------------------------------------------------------------------------
fn dos_key_word(key: c_int) -> u16 {
    match key {
        265 => 0x4800,       // UP
        264 => 0x5000,       // DOWN
        263 => 0x4b00,       // LEFT
        262 => 0x4d00,       // RIGHT
        87 => 0x4800,        // W -> UP   (WASD arrows)
        65 => 0x4b00,        // A -> LEFT
        83 => 0x5000,        // S -> DOWN
        68 => 0x4d00,        // D -> RIGHT
        268 => 0x4700,       // HOME
        269 => 0x4f00,       // END
        257 | 335 => 0x1c0d, // ENTER / KP_ENTER
        256 => 0x011b,       // ESC
        32 => 0x3920,        // SPACE
        259 => 0x0e08,       // BACKSPACE
        _ => 0,
    }
}

fn dos_release_word(key: c_int) -> u16 {
    let scan: u8 = match key {
        265 => 0x48,
        264 => 0x50,
        263 => 0x4b,
        262 => 0x4d,
        87 => 0x48,
        65 => 0x4b,
        83 => 0x50,
        68 => 0x4d,
        268 => 0x47,
        269 => 0x4f,
        257 | 335 => 0x1c,
        256 => 0x01,
        32 => 0x39,
        259 => 0x0e,
        _ => return 0,
    };
    // Release word: scan byte with bit 7 set, ASCII byte 0.
    (((scan | 0x80) as u16) << 8) | 0x00
}

fn dos_word_for_char(cp: c_int) -> u16 {
    if cp < 32 || cp > 126 {
        return 0;
    }
    let c = cp as u8;
    let sc: u8 = if c >= b'a' && c <= b'z' {
        if c == b'a' {
            0x1e
        } else {
            0x30 + (c - b'b')
        }
    } else if c >= b'A' && c <= b'Z' {
        let lc = c + 32;
        if lc == b'a' {
            0x1e
        } else {
            0x30 + (lc - b'b')
        }
    } else if c >= '1' as u8 && c <= '9' as u8 {
        0x02 + (c - '1' as u8)
    } else if c == '0' as u8 {
        0x0b
    } else {
        return 0;
    };
    ((sc as u16) << 8) | (c as u16)
}

// In-process key ring: Raylib polls fast, the engine loop consumes AT MOST one
// key per step (exactly like the shm-ring design in siriel_window.c). A ring,
// not a single slot, so fast menu navigation never drops a key.
struct KeyRing {
    buf: [u16; 16],
    wr: usize,
    rd: usize,
}

impl KeyRing {
    fn new() -> Self {
        KeyRing {
            buf: [0; 16],
            wr: 0,
            rd: 0,
        }
    }
    fn push(&mut self, w: u16) {
        if (self.wr - self.rd) >= 16 {
            return; // full: drop
        }
        self.buf[self.wr % 16] = w;
        self.wr += 1;
    }
    fn empty(&self) -> bool {
        self.wr == self.rd
    }
    fn pop(&mut self) -> u16 {
        if self.empty() {
            return 0;
        }
        let w = self.buf[self.rd % 16];
        self.rd += 1;
        w
    }
}

fn main() {
    let step_ms: u64 = env::var("SIRIEL_STEP_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(33);

    // The C engine loads MAIN.DAT / SIRIEL35.DAT via RELATIVE paths, so it must
    // run from the data directory (else the palette is all-zero and every frame
    // is black). chdir BEFORE InitWindow/siriel_init().
    let data_dir = resolve_data_dir();
    std::env::set_current_dir(&data_dir).unwrap_or_else(|e| {
        panic!(
            "cannot chdir into data dir {:?}: {}\n\
             The C engine loads MAIN.DAT via a relative path, so it must run\n\
             from the data directory. Set SIRIEL_DATA_DIR to fix.",
            data_dir, e
        );
    });
    println!("[siriel-window] chdir -> {:?}", data_dir);

    // --- Raylib window (mirrors siriel_window.c) ---
    // Optional readability boost: scale the 640x480 framebuffer up into a
    // larger window so the small pixel font is readable. The ENGINE output is
    // untouched — this only changes how we blit it. Default is 1:1 (no
    // upscaling) — set SIRIEL_SCALE=2/3 to enlarge.
    let scale: usize = env::var("SIRIEL_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1); // default 1:1 (no upscaling) — set SIRIEL_SCALE=2/3 to enlarge

    let win_w = FW * scale;
    let win_h = FH * scale;

    let title = unsafe {
        CStr::from_bytes_with_nul_unchecked(b"Siriel 3.5  (Rust + Raylib)\0")
            .to_str()
            .unwrap()
    };
    unsafe {
        InitWindow(
            win_w as c_int,
            win_h as c_int,
            title.as_ptr() as *const c_char,
        );
        // Do NOT let ESC close the window: we forward KEY_ESCAPE to the engine.
        SetExitKey(KEY_NULL);
        SetWindowMinSize(FW as c_int, FH as c_int);
        SetTargetFPS(60);
    }
    println!(
        "[siriel-window] window {}x{}, scale {}x (SIRIEL_SCALE)",
        win_w, win_h, scale
    );

    // Upload surface: one CPU buffer, re-uploaded every frame.
    let mut fb = vec![0u8; FB_BYTES];
    let img = Image {
        data: fb.as_mut_ptr() as *mut c_void,
        width: FW as u32,
        height: FH as u32,
        format: PF_R8G8B8,
        mipmaps: 1,
    };
    let tex = unsafe { LoadTextureFromImage(img) };
    // NEAREST (POINT) filter keeps the pixel font crisp when scaled up.
    unsafe {
        SetTextureFilter(tex, TEXTURE_FILTER_POINT);
    }

    let white = Color::rgb(255, 255, 255);
    let bg = Color::rgb(18, 18, 22);

    // --- engine lifecycle ---
    unsafe { siriel_init() };

    let mut ring = KeyRing::new();
    // Track which physical keys are currently held down (indexed by Raylib
    // KEY_*), exactly like siriel_window.c's `g_down[MAX_KEYS]`. We only emit a
    // key-RELEASE (break) word for a key we actually saw PRESSED, otherwise a
    // stale/spurious release for an unrelated key could land in the ring and
    // be fed to the engine. ESC is forwarded to the engine (see SetExitKey
    // below), so it must NOT close the window here.
    let mut g_down = [false; 512];
    let mut g_clock: i64 = 0;
    let mut step: u64 = 0;
    let mut last_state: c_int = -1;
    let max_steps: u64 = env::var("SIRIEL_MAX_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0); // 0 = run until window close / state 9
    let dump_dir = env::var("SIRIEL_DUMP_DIR").ok();

    while !unsafe { WindowShouldClose() } {
        // ---- Keyboard: poll Raylib, queue DOS key words into the ring ----
        let mut k;
        loop {
            k = unsafe { GetKeyPressed() };
            if k <= 0 {
                break;
            }
            if (k as usize) < g_down.len() {
                g_down[k as usize] = true;
            }
            let w = dos_key_word(k);
            if w != 0 {
                ring.push(w);
            }
        }
        // Key RELEASES: only emit a break word for a key we actually pressed
        // (g_down[i]) and that Raylib reports released THIS frame -- mirrors
        // siriel_window.c. A release clears the engine's Klx[scan] stuck-key
        // latch so a let-go key does not keep moving the avatar.
        let mut i = 0;
        while i < g_down.len() {
            if g_down[i] && unsafe { IsKeyReleased(i as c_int) } {
                g_down[i] = false;
                let w = dos_release_word(i as c_int);
                if w != 0 {
                    ring.push(w);
                }
            }
            i += 1;
        }
        let mut ch;
        loop {
            ch = unsafe { GetCharPressed() };
            if ch <= 0 {
                break;
            }
            let w = dos_word_for_char(ch);
            if w != 0 {
                ring.push(w);
            }
        }

        // ---- Engine tick: one key, then clock + step (proven order) ----
        if !ring.empty() {
            let kwd = ring.pop();
            unsafe { siriel_press_key(kwd) };
        }
        g_clock += 77;
        unsafe { siriel_set_clock(g_clock as c_int) };
        unsafe { siriel_step() };

        let state = unsafe { siriel_state() };
        if state != last_state {
            println!("[siriel-window] step={:>5} state={}", step, state);
            last_state = state;
        }

        // Copy the C framebuffer into our CPU buffer for the upload.
        unsafe {
            std::ptr::copy_nonoverlapping(siriel_framebuffer(), fb.as_mut_ptr(), FB_BYTES);
        }

        // Optional per-frame PPM dump for debugging (SIRIEL_DUMP_DIR=path),
        // mirroring main.rs. Lets us diff frames without a display.
        if let Some(ref dir) = dump_dir {
            let path: PathBuf = [dir.as_str(), &format!("frame_{:04}.ppm", step)]
                .iter()
                .collect();
            match build_ppm(&fb) {
                Ok(ppm) => {
                    if let Err(e) = std::fs::write(&path, ppm) {
                        eprintln!("[dump] FAILED {:?}: {}", path, e);
                    }
                }
                Err(_) => eprintln!("[dump] build_ppm failed at step {}", step),
            }
        }

        // Terminal state 9 (quit from main menu) ends the run.
        if state == 9 {
            println!("[siriel-window] engine done (state=9) at step={}", step);
            break;
        }
        if max_steps != 0 && step >= max_steps {
            println!(
                "[siriel-window] reached max_steps={} at state={}",
                max_steps, state
            );
            break;
        }

        // ---- Render: upload the core's framebuffer, then blit ----
        unsafe {
            UpdateTexture(tex, fb.as_ptr() as *const c_void);
            BeginDrawing();
            ClearBackground(bg);
            // Scale the 640x480 framebuffer up into the full window so the
            // small pixel font is readable. NEAREST filter (set above) keeps
            // edges crisp. scale==1 => identical to siriel_window.c.
            // (We always draw it: it holds the last good frame, so we never
            // show a cleared background between engine steps.)
            let src = Rectangle {
                x: 0.0,
                y: 0.0,
                width: FW as f32,
                height: FH as f32,
            };
            let dst = Rectangle {
                x: 0.0,
                y: 0.0,
                width: win_w as f32,
                height: win_h as f32,
            };
            let origin = Vector2 { x: 0.0, y: 0.0 };
            DrawTexturePro(tex, src, dst, origin, 0.0, white);
            EndDrawing();
        }

        step += 1;
        if step_ms > 0 {
            std::thread::sleep(Duration::from_millis(step_ms));
        }
    }

    unsafe {
        UnloadTexture(tex);
        CloseWindow();
        siriel_shutdown();
    }
    println!("[siriel-window] exit 0 after {} steps", step);
}

/// Where the C engine expects to be run from. Precedence: SIRIEL_DATA_DIR >
/// sibling `data` symlink resolved from the binary location > ../siriel-c/data.
fn resolve_data_dir() -> PathBuf {
    if let Ok(s) = env::var("SIRIEL_DATA_DIR") {
        if !s.is_empty() {
            return PathBuf::from(s);
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            if let Some(root) = bin_dir.parent().and_then(|p| p.parent()) {
                if let Ok(target) = std::fs::read_link(root.join("data")) {
                    if target.is_absolute() {
                        return target;
                    }
                    if let Some(t) = target.to_str() {
                        return root.join(t);
                    }
                }
            }
        }
    }
    PathBuf::from("../siriel-c/data")
}

/// Encode one 640x480x24 framebuffer as a PPM3 byte vector (mirrors main.rs).
fn build_ppm(fb: &[u8]) -> Result<Vec<u8>, ()> {
    if fb.len() != FB_BYTES {
        return Err(());
    }
    let mut out = Vec::with_capacity(FB_BYTES + 16);
    out.extend_from_slice(b"P6\n640 480\n255\n");
    out.extend_from_slice(fb);
    Ok(out)
}
