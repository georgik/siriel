// window_macroquad.rs — Macroquad *windowed* driver for the 100% C ref lib.
//
// This is the alternate graphics backend, feature-gated behind the `macroquad`
// Cargo feature. It drives the SAME 100% C engine as `src/window.rs` (Raylib):
// the engine is still all C (engine.c + flic + load235 + …); this driver only
// opens a Macroquad window, polls the keyboard, ticks `siriel_step()`, uploads
// the C framebuffer every frame and blits it.
//
//   * opens a Macroquad window,
//   * polls the keyboard and feeds DOS key words into the engine (the SAME
//     `dos_key_word` / `dos_release_word` / `dos_word_for_char` mapping as the
//     Raylib driver, so the engine sees identical input),
//   * ticks siriel_step() (clock, then step — same proven order as
//     siriel_window.c / this file's Raylib sibling),
//   * uploads the C framebuffer (24-bit RGB -> 32-bit RGBA) every frame and
//     blits it scaled into the window.
//
// So the *behaviour* is produced by C; only the window/input/render layer is
// Rust + Macroquad. Swap this driver for the Raylib one (see src/window.rs) or
// the headless one (see src/main.rs) and the engine behaviour is identical.
//
// Build/run it with:
//   cargo run --no-default-features --features macroquad --bin siriel-window-mq
//
// Run it from the data dir (the engine reads MAIN.DAT / SIRIEL35.DAT by
// relative name) — the driver chdir's there automatically.

#![cfg(feature = "macroquad")]

use std::collections::HashSet;
use std::env;
#[cfg(target_arch = "wasm32")]
use std::future::Future;
use std::os::raw::c_int;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
#[cfg(target_arch = "wasm32")]
use std::pin::Pin;
#[cfg(target_arch = "wasm32")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_arch = "wasm32")]
use std::task::{Context, Poll};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

// wasm-only console logger. Rust `eprintln!` has no stderr stream on wasm, so
// instrumented paths route through the browser console here (debug aid only).
#[cfg(target_arch = "wasm32")]
fn clog(s: &str) {
    web_sys::console::log_1(&s.into());
}

mod ffi;
mod modules;

use ffi::*;

// wasm32 only: pull the DAT file list + cache from the datx module so the
// browser can preload the Siriel *.DAT files before the engine runs.
#[cfg(target_arch = "wasm32")]
use modules::datx::{dat_cache, DAT_FILES};

// --- wasm-bindgen runtime bootstrap (wasm target only) ----------------------
//
// rustc lowers the `Clone` impl of `String` / `Vec` / `Box` on wasm32 to a
// `clone_ref` *intrinsic*. That intrinsic is only defined when the wasm-bindgen
// runtime is linked in (it provides the `__externref_table_alloc` / heap setup
// that `clone_ref` hooks into). A bare std-only wasm has no such export, so the
// `wasm-bindgen` glue step aborts with:
//
//     error: failed to find intrinsics to enable `clone_ref` function
//
// Referenced upstream as trunk-rs/trunk#959 / trunk-rs/trunk#951. The smallest
// thing that pulls the runtime in is an empty `#[wasm_bindgen] extern "C"` block
// (an annotated item forces the `__externref_table_alloc` export to be emitted).
// Harmless on non-wasm targets, where the attribute is a no-op.
#[allow(unused_imports)]
use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen]
extern "C" {}

// --- end wasm-bindgen runtime bootstrap -------------------------------------

use macroquad::input::{
    get_char_pressed, is_key_pressed, is_key_released, is_quit_requested, prevent_quit, KeyCode,
};
use macroquad::prelude::*;

// The keys we translate into Siriel DOS key words. Macroquad exposes per-key
// edge events (`is_key_pressed` / `is_key_released`) rather than Raylib's
// drained press queue, so we poll exactly these variants each frame. Alphanumeric
// characters come separately via `get_char_pressed()` -> `dos_word_for_char`.
fn polled_keys() -> [KeyCode; 14] {
    [
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::W,
        KeyCode::A,
        KeyCode::S,
        KeyCode::D,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::Enter,
        KeyCode::Escape,
        KeyCode::Space,
        KeyCode::Backspace,
    ]
}

#[macroquad::main("Siriel 3.5  (Rust + Macroquad)")]
async fn main() {
    // Install the panic hook so a Rust panic prints its real message to the
    // browser console instead of an opaque "RuntimeError: unreachable".
    // (wasm-only: it routes through web_sys::console, which has no native form.)
    #[cfg(target_arch = "wasm32")]
    console_error_panic_hook::set_once();
    eprintln!("[driver] main() start");

    // -----------------------------------------------------------------------
    // Window sizing (mirrors src/window.rs).
    // -----------------------------------------------------------------------
    // The engine framebuffer is 640x480. Optional readability boost: scale it up
    // into a larger window so the small pixel font is readable. The ENGINE
    // output is untouched — this only changes how we blit it. Default is 1:1
    // (no upscaling) — set SIRIEL_SCALE=2/3 to enlarge.
    let scale: usize = env::var("SIRIEL_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1);

    let win_w = FW * scale;
    let win_h = FH * scale;

    // -----------------------------------------------------------------------
    // Frame pacing.
    //   * SIRIEL_FPS  : max frames per second (default 60). Macroquad has no
    //                   SetTargetFPS(), so we throttle with a fixed-timestep wake
    //                   schedule at the bottom of the loop.
    //   * SIRIEL_STEP_MS: if set and > 0, this is the per-frame delay and OVERRIDES
    //                   SIRIEL_FPS (mirrors the Raylib / headless drivers).
    // -----------------------------------------------------------------------
    let target_fps: u64 = env::var("SIRIEL_FPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or(60);
    let step_ms: u64 = env::var("SIRIEL_STEP_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let frame_dur = Duration::from_millis(if step_ms > 0 {
        step_ms
    } else {
        1000 / target_fps.max(1)
    });

    // -----------------------------------------------------------------------
    // Data dir / DAT preload BEFORE siriel_init().
    //
    // The C engine loads MAIN.DAT / SIRIEL35.DAT by RELATIVE name, so it must
    // run from the data directory, else the palette is all-zero and every frame
    // is black.
    //
    //   * native  : chdir into the resolved data dir (SIRIEL_DATA_DIR > the
    //                `data` symlink next to the binary > ../siriel-c/data).
    //   * wasm    : std::env::set_current_dir is unsupported on wasm32 (it
    //                panics), so instead we prefetch the DAT files from the
    //                server into the datx cache (see src/modules/datx.rs). The
    //                engine then reads them by name via load_dat(), which never
    //                touches the filesystem.
    // -----------------------------------------------------------------------
    #[cfg(not(target_arch = "wasm32"))]
    {
        let data_dir = resolve_data_dir();
        std::env::set_current_dir(&data_dir).unwrap_or_else(|e| {
            panic!(
                "cannot chdir into data dir {:?}: {}\n\
                 The C engine loads MAIN.DAT via a relative path, so it must run\n\
                 from the data directory. Set SIRIEL_DATA_DIR to fix.",
                data_dir, e
            );
        });
        println!("[siriel-window-mq] chdir -> {:?}", data_dir);
    }
    #[cfg(target_arch = "wasm32")]
    {
        eprintln!("[driver] wasm: prefetching DAT files before siriel_init()");
        // Run the async prefetch on the JS event loop (wasm-bindgen's own
        // scheduler), NOT on macroquad's exec. macroquad's exec uses a waker
        // that PANICS on external wake (see macroquad/src/exec.rs), but a
        // JsFuture's promise-resolution callback calls wake_by_ref() from a
        // JS callback — so awaiting JsFuture directly inside #[macroquad::main]
        // would trap. spawn_local gives it a proper, non-panicking waker.
        wasm_bindgen_futures::spawn_local(async {
            prefetch_dats().await;
            let snapshot: Vec<(String, usize)> = dat_cache()
                .lock()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.len()))
                .collect();
            clog(&format!(
                "[driver] wasm: prefetch done, cache entries = {}",
                snapshot.len()
            ));
            for (k, n) in &snapshot {
                clog(&format!("[driver]   cached key: {} ({} bytes)", k, n));
            }
            PREFETCH_DONE.store(true, Ordering::SeqCst);
        });
        // Block the driver until the prefetch completes. PrefetchWaitFuture
        // polls the flag once per frame and registers NO external waker, so it
        // is safe to .await here (macroquad re-polls it every frame).
        PrefetchWaitFuture {
            ready: || PREFETCH_DONE.load(Ordering::SeqCst),
        }
        .await;
        let n = dat_cache().lock().unwrap().len();
        clog(&format!(
            "[driver] wasm: prefetch returned, cache entries = {}",
            n
        ));
    }

    // Request the window size (takes DPI into account). The engine framebuffer
    // is 640x480; scale enlarges it for readability.
    request_new_screen_size(win_w as f32, win_h as f32);

    // Do NOT let the window-manager close button hard-terminate the process: we
    // forward KEY_ESCAPE to the engine (like the Raylib driver's SetExitKey
    // KEY_NULL). Instead the close button sets `quit_requested`, which we poll
    // each frame — the Macroquad equivalent of Raylib's WindowShouldClose().
    prevent_quit();

    // -----------------------------------------------------------------------
    // Keyboard: map Macroquad KeyCode -> Siriel's DOS key words
    // (scan << 8 | ascii), mirroring src/window.rs. The engine's JxGRAF menu
    // matcher expects exactly these words.
    // -----------------------------------------------------------------------
    fn dos_key_word(key: KeyCode) -> u16 {
        match key {
            KeyCode::Up | KeyCode::W => 0x4800,    // UP
            KeyCode::Down | KeyCode::S => 0x5000,  // DOWN
            KeyCode::Left | KeyCode::A => 0x4b00,  // LEFT
            KeyCode::Right | KeyCode::D => 0x4d00, // RIGHT
            KeyCode::Home => 0x4700,               // HOME
            KeyCode::End => 0x4f00,                // END
            KeyCode::Enter => 0x1c0d,              // ENTER
            KeyCode::Escape => 0x011b,             // ESC
            KeyCode::Space => 0x3920,              // SPACE
            KeyCode::Backspace => 0x0e08,          // BACKSPACE
            _ => 0,
        }
    }

    fn dos_release_word(key: KeyCode) -> u16 {
        let scan: u8 = match key {
            KeyCode::Up | KeyCode::W => 0x48,
            KeyCode::Down | KeyCode::S => 0x50,
            KeyCode::Left | KeyCode::A => 0x4b,
            KeyCode::Right | KeyCode::D => 0x4d,
            KeyCode::Home => 0x47,
            KeyCode::End => 0x4f,
            KeyCode::Enter => 0x1c,
            KeyCode::Escape => 0x01,
            KeyCode::Space => 0x39,
            KeyCode::Backspace => 0x0e,
            _ => return 0,
        };
        // Release word: scan byte with bit 7 set, ASCII byte 0.
        (((scan | 0x80) as u16) << 8) | 0x00
    }

    fn dos_word_for_char(cp: u32) -> u16 {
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

    // In-process key ring: Macroquad polls fast, the engine loop consumes AT
    // MOST one key per step (exactly like the shm-ring design in
    // siriel_window.c). A ring, not a single slot, so fast menu navigation
    // never drops a key.
    let mut ring = KeyRing::new();

    // Track which physical keys are currently held down, exactly like
    // src/window.rs's `g_down[MAX_KEYS]`. We only emit a key-RELEASE (break)
    // word for a key we actually saw PRESSED, otherwise a stale/spurious
    // release for an unrelated key could land in the ring and be fed to the
    // engine. ESC is forwarded to the engine (see prevent_quit above), so it
    // must NOT close the window here.
    let mut held: HashSet<KeyCode> = HashSet::new();

    // The C framebuffer as 32-bit RGBA (Macroquad uploads R8G8B8A8; the
    // engine's framebuffer is 24-bit RGB, so we expand it each frame).
    let mut rgba: Vec<u8> = vec![0u8; FW * FH * 4];
    // The texture is created once and re-uploaded every frame via
    // `Texture2D::update_from_bytes`.
    let tex = Texture2D::from_rgba8(FW as u16, FH as u16, &rgba);
    // NEAREST (Point) filter keeps the pixel font crisp when scaled up,
    // matching the Raylib driver's SetTextureFilter POINT.
    tex.set_filter(FilterMode::Nearest);

    let white = WHITE;
    let bg = Color {
        r: 18.0,
        g: 18.0,
        b: 22.0,
        a: 1.0,
    };

    // --- engine lifecycle ---
    #[cfg(target_arch = "wasm32")]
    clog("[driver] wasm: calling siriel_init()");
    unsafe { siriel_init() };
    println!(
        "[siriel-window-mq] window {}x{}, scale {}x (SIRIEL_SCALE), {} FPS",
        win_w, win_h, scale, target_fps
    );

    let mut g_clock: i64 = 0;
    let mut step: u64 = 0;
    let mut last_state: c_int = -1;
    let mut state: c_int = 0;
    let max_steps: u64 = env::var("SIRIEL_MAX_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0); // 0 = run until window close / state 9
                       // Per-frame PPM dumps need a filesystem — only meaningful on native. On
                       // wasm the dump block below is cfg-gated out, so keep dump_dir None there.
    #[cfg(not(target_arch = "wasm32"))]
    let dump_dir = env::var("SIRIEL_DUMP_DIR").ok();
    #[cfg(target_arch = "wasm32")]
    #[allow(unused_variables)] // the PPM-dump block that reads it is native-only
    let dump_dir: Option<String> = None;

    // Fixed-timestep wake schedule. `wake_at` is the target *start* time of the
    // next frame, so the engine ticks at SIRIEL_FPS / SIRIEL_STEP_MS regardless
    // of the display's refresh rate. Native uses `std::time::Instant`; wasm32 has
    // no `Instant` (it panics with "time not implemented on this platform"), so
    // it uses macroquad's cross-platform monotonic clock (`miniquad::date::now()`)
    // via `macroquad::time::get_time()`.
    #[cfg(not(target_arch = "wasm32"))]
    let mut wake_at = Instant::now() + frame_dur;
    // wasm: fixed-rate engine scheduler. miniquad paces the loop to the display
    // refresh rate (requestAnimationFrame), so on a high-refresh panel the
    // engine would otherwise step far too fast. We advance the engine only when
    // this wall-clock target is reached (see `do_step` below).
    #[cfg(target_arch = "wasm32")]
    let mut next_step_at = macroquad::time::get_time();
    // wasm: tick-rate diagnostic (open gap #1 — browser speed). Timestamp of
    // the last periodic tick log, used to compute the measured steps/sec.
    #[cfg(target_arch = "wasm32")]
    let mut last_tick_log_t = macroquad::time::get_time();

    loop {
        // ---- Quit: the window-manager close button sets quit_requested (we
        // called prevent_quit() so it does not hard-terminate). This is the
        // Macroquad equivalent of Raylib's WindowShouldClose(). ----
        if is_quit_requested() {
            println!("[siriel-window-mq] window closed");
            break;
        }

        // ---- Keyboard: poll Macroquad, queue DOS key words into the ring ----
        // Presses: Macroquad has no global key-press queue (unlike Raylib's
        // GetKeyPressed()), so poll the specific keys we care about via
        // `is_key_pressed` (edge, this frame). Equivalent outcome: a press
        // queues its DOS word just like Raylib's GetKeyPressed() loop would.
        for k in polled_keys() {
            if is_key_pressed(k) {
                held.insert(k);
                let w = dos_key_word(k);
                if w != 0 {
                    ring.push(w);
                }
            }
        }
        // Key RELEASES: only emit a break word for a key we actually pressed
        // (in `held`) that Macroquad reports released THIS frame -- mirrors
        // src/window.rs. A release clears the engine's Klx[scan] stuck-key
        // latch so a let-go key does not keep moving the avatar.
        for k in held.clone() {
            if is_quit_requested() {
                break;
            }
            if is_key_released(k) {
                held.remove(&k);
                let w = dos_release_word(k);
                if w != 0 {
                    ring.push(w);
                }
            }
        }
        // Character input: `get_char_pressed()` consumes one char from the queue.
        if let Some(ch) = get_char_pressed() {
            let w = dos_word_for_char(ch as u32);
            if w != 0 {
                ring.push(w);
            }
        }

        // ---- Engine tick (fixed rate) ----
        // The engine is deterministic in its own clock (g_clock += 77 / step),
        // so the *perceived* speed is the number of steps per second. Native
        // steps every frame because Raylib already throttles its render loop to
        // 60 FPS. On wasm, miniquad paces the loop to the DISPLAY refresh rate
        // (requestAnimationFrame) — e.g. 144 Hz on a fast panel — which would
        // step the engine 2.4x too fast. So on wasm we advance the engine only
        // when a fixed wall-clock interval has elapsed (driven by macroquad's
        // cross-platform monotonic clock `get_time()`), and render every display
        // frame holding the last engine frame. This decouples the engine rate
        // from the display rate, and swaps the buffer exactly once per display
        // frame. (The previous "poll next_frame() in a loop" hack swapped
        // several times per step and flashed the screen — that is a regression
        // we avoid here.)
        #[cfg(target_arch = "wasm32")]
        let do_step = macroquad::time::get_time() >= next_step_at;
        #[cfg(not(target_arch = "wasm32"))]
        let do_step = true;

        if do_step {
            // one key, then clock + step (proven order)
            if !ring.empty() {
                unsafe { siriel_press_key(ring.pop()) };
            }
            g_clock += 77;
            unsafe { siriel_set_clock(g_clock as c_int) };
            unsafe { siriel_step() };
            step += 1;

            state = unsafe { siriel_state() };
            if state != last_state {
                println!("[siriel-window-mq] step={:>5} state={}", step, state);
                last_state = state;
            }

            #[cfg(target_arch = "wasm32")]
            {
                // Tick-rate diagnostic (open gap #1 — browser speed). Every 60
                // engine steps, log the step count + wall-clock seconds + the
                // measured steps/sec over that window. A browser harness parses
                // these lines to confirm the fixed-update gate holds the engine
                // at SIRIEL_FPS regardless of the display refresh rate. This is
                // pure logging — it does NOT change engine behavior or pacing.
                if step % 60 == 0 {
                    let now = macroquad::time::get_time();
                    let dt = now - last_tick_log_t;
                    last_tick_log_t = now;
                    let rate = if dt > 0.0 { 60.0 / dt } else { 0.0 };
                    // NB: clog, NOT println! — Rust's stdout/stderr have no
                    // console stream on wasm32 (see the clog doc comment), so
                    // println! diagnostics are invisible in the browser.
                    clog(&format!(
                        "[siriel-window-mq] tick step={} t={:.2}s rate={:.1}/s",
                        step, now, rate
                    ));
                }
            }

            #[cfg(target_arch = "wasm32")]
            {
                // schedule the next step; shed load if we fell behind
                next_step_at += frame_dur.as_secs_f64();
                let now = macroquad::time::get_time();
                if now - next_step_at > frame_dur.as_secs_f64() {
                    next_step_at = now;
                }
            }
        }

        // Copy the C framebuffer (24-bit RGB) and expand to 32-bit RGBA for the
        // upload. Read directly from the engine pointer for the duration of the
        // expansion (it is only valid until the next siriel_step()).
        {
            let fb = unsafe { std::slice::from_raw_parts(siriel_framebuffer(), FB_BYTES) };
            for i in 0..(FW * FH) {
                let s = i * 3;
                let d = i * 4;
                rgba[d] = fb[s];
                rgba[d + 1] = fb[s + 1];
                rgba[d + 2] = fb[s + 2];
                rgba[d + 3] = 255;
            }
        }

        // Optional per-frame PPM dump for debugging (SIRIEL_DUMP_DIR=path),
        // mirroring main.rs / src/window.rs. Lets us diff frames without a
        // display. Not available on wasm (no filesystem there).
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(ref dir) = dump_dir {
            let fb = unsafe { std::slice::from_raw_parts(siriel_framebuffer(), FB_BYTES) };
            let path: PathBuf = [dir.as_str(), &format!("frame_{:04}.ppm", step)]
                .iter()
                .collect();
            let ppm = build_ppm(fb);
            if let Err(e) = std::fs::write(&path, ppm) {
                eprintln!("[dump] FAILED {:?}: {}", path, e);
            }
        }

        // ---- Render: upload the core's framebuffer, then blit scaled ----
        // Rendered on EVERY display frame (including wasm non-step frames) so we
        // hold the last engine frame and never tear between steps.
        tex.update_from_bytes(FW as u32, FH as u32, &rgba);
        clear_background(bg);

        // Draw the 640x480 framebuffer preserving its 4:3 aspect — NEVER stretch
        // it to the live window size. The previous code used
        // `dest_size = (screen_width(), screen_height())`, but the real window
        // drifts away from 640x480 (window-manager sizing, decorations, DPI,
        // resize-event timing), so the 4:3 image got squashed / mis-aligned to
        // match the wrong aspect (e.g. 640x448 under X11 -> "squashed to the
        // top", "incorrect alignment", "only sometimes"). This mirrors the C
        // driver (siriel_window.c), which calls raylib's `DrawTexture(tex,0,0)`
        // — the texture is drawn at its NATURAL 640x480 size, never stretched.
        // We compute the largest centered 4:3 rectangle that fits the screen and
        // draw into it, so the image is always correctly proportioned and fills
        // the window (letterboxing on a wrong-aspect screen).
        {
            let sw = screen_width().max(1.0);
            let sh = screen_height().max(1.0);
            // Intended size after SIRIEL_SCALE (uniform -> aspect preserved).
            let tw = FW as f32 * (scale as f32);
            let th = FH as f32 * (scale as f32);
            let fit = (sw / tw).min(sh / th).max(0.0);
            let dest_w = (tw * fit).max(1.0);
            let dest_h = (th * fit).max(1.0);
            let dest_x = (sw - dest_w) / 2.0;
            let dest_y = (sh - dest_h) / 2.0;
            draw_texture_ex(
                &tex,
                dest_x,
                dest_y,
                white,
                DrawTextureParams {
                    dest_size: Some(Vec2::new(dest_w, dest_h)),
                    ..Default::default()
                },
            );
        }

        // Frame pacing.
        //   * native : Raylib already throttles its render loop to 60 FPS; we
        //              additionally sleep until wake_at when SIRIEL_STEP_MS is
        //              set. One buffer swap per frame.
        //   * wasm   : miniquad paces the loop to the display refresh rate via
        //              requestAnimationFrame, so a single next_frame() is the
        //              correct one-swap-per-frame throttle. Engine stepping is
        //              rate-limited separately above (do_step), so we never
        //              spin next_frame() here (that caused the screen flash).
        next_frame().await;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let now = Instant::now();
            if wake_at > now {
                std::thread::sleep(wake_at - now);
            }
            wake_at = Instant::now() + frame_dur;
        }

        // Terminal state 9 (quit from main menu) ends the run.
        if state == 9 {
            println!("[siriel-window-mq] engine done (state=9) at step={}", step);
            break;
        }
        if max_steps != 0 && step >= max_steps {
            println!(
                "[siriel-window-mq] reached max_steps={} at state={}",
                max_steps, state
            );
            break;
        }
    }

    unsafe { siriel_shutdown() };
    println!("[siriel-window-mq] exit 0 after {} steps", step);
}

/// Where the C engine expects to be run from. Precedence: SIRIEL_DATA_DIR >
/// sibling `data` symlink resolved from the binary location > ../siriel-c/data.
/// (native only — wasm has no executable path / cwd; the DAT files are instead
/// fetched from the server, see `prefetch_dats`.)
#[cfg(not(target_arch = "wasm32"))]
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

// ---------------------------------------------------------------------------
// wasm32 DAT prefetch (browser).
//
// The engine reads MAIN.DAT / SIRIEL35.DAT synchronously, but a browser can
// only obtain the bytes via an async `fetch`. So we kick off each `fetch`
// here (from a task spawned on the JS event loop — see `amain`) and stash the
// bytes in the datx cache. `load_dat()` then returns them synchronously — the
// read path is byte-for-byte identical to the native disk read.
// ---------------------------------------------------------------------------

// Set by the spawned prefetch task when every DAT has been fetched, so
// `amain` can wait for it without ever registering an external waker (which
// would trip macroquad's exec panic — see `PrefetchWaitFuture`).
#[cfg(target_arch = "wasm32")]
static PREFETCH_DONE: AtomicBool = AtomicBool::new(false);

// Resolves when `ready()` returns true. It polls the flag once per frame and
// registers NO waker that fires from outside macroquad's frame loop, so it is
// safe to `.await` inside `#[macroquad::main]`'s async main. (A `JsFuture`
// cannot be awaited there directly: its promise-resolution callback calls
// `wake_by_ref()`, and macroquad's exec waker panics on external wake.)
#[cfg(target_arch = "wasm32")]
struct PrefetchWaitFuture<F: Fn() -> bool> {
    ready: F,
}

#[cfg(target_arch = "wasm32")]
impl<F: Fn() -> bool> Future for PrefetchWaitFuture<F> {
    type Output = ();
    fn poll(self: Pin<&mut Self>, _cx: &mut Context) -> Poll<()> {
        let this = unsafe { self.get_unchecked_mut() };
        if (this.ready)() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

/// Prefetch every entry of `DAT_FILES` (awaiting each response) into the datx
/// cache. Called once, before `siriel_init()`. wasm32 only.
#[cfg(target_arch = "wasm32")]
async fn prefetch_dats() {
    for name in DAT_FILES {
        fetch_store(name).await;
    }
}

/// Fetch one DAT file from the server (relative to index.html) and store its
/// bytes in the datx cache. wasm32 only.
#[cfg(target_arch = "wasm32")]
async fn fetch_store(name: &'static str) {
    use wasm_bindgen::JsCast;
    let win = match web_sys::window() {
        Some(w) => w,
        None => {
            eprintln!("[datx] no window; cannot fetch {}", name);
            return;
        }
    };
    let promise = win.fetch_with_str(name);
    let resp_val = match wasm_bindgen_futures::JsFuture::from(promise).await {
        Ok(v) => v,
        Err(e) => {
            web_sys::console::error_2(&format!("[datx] fetch({}) rejected:", name).into(), &e);
            return;
        }
    };
    let resp: web_sys::Response = resp_val.unchecked_into();
    if resp.status() != 200 {
        eprintln!("[datx] fetch({}) -> HTTP {}", name, resp.status());
        return;
    }
    let buf_promise = match resp.array_buffer() {
        Ok(p) => p,
        Err(e) => {
            web_sys::console::error_2(
                &format!("[datx] {} .array_buffer() failed:", name).into(),
                &e,
            );
            return;
        }
    };
    let buf_val = match wasm_bindgen_futures::JsFuture::from(buf_promise).await {
        Ok(v) => v,
        Err(e) => {
            web_sys::console::error_2(
                &format!("[datx] {} array_buffer rejected:", name).into(),
                &e,
            );
            return;
        }
    };
    let buf: js_sys::ArrayBuffer = buf_val.unchecked_into();
    let arr = js_sys::Uint8Array::new(&buf);
    let bytes = arr.to_vec();
    clog(&format!("[datx] cached {} ({} bytes)", name, bytes.len()));
    dat_cache().lock().unwrap().insert(name.to_string(), bytes);
}

/// Encode one 640x480x24 framebuffer as an uncompressed PPM3 byte vector
/// (mirrors main.rs / src/window.rs). (native only — wasm has no filesystem to
/// dump to.)
#[cfg(not(target_arch = "wasm32"))]
fn build_ppm(fb: &[u8]) -> Vec<u8> {
    assert_eq!(fb.len(), FB_BYTES, "framebuffer size mismatch");
    let mut out = Vec::with_capacity(FB_BYTES + 16);
    out.extend_from_slice(b"P6\n640 480\n255\n");
    out.extend_from_slice(fb);
    out
}

/// In-process key ring: Macroquad polls fast, the engine loop consumes AT MOST
// one key per step (exactly like the shm-ring design in
// siriel_window.c). A
// ring, not a single slot, so fast menu navigation never drops a key.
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
