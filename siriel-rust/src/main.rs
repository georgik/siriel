// main.rs — headless driver for the C ref lib.
//
// This is the "same working version" baseline: it links the C ref lib
// (built by build.rs -> make_c_reflib.sh) and drives the engine exactly the
// way siriel_window.c does, but headless (no Raylib window). It dumps one PPM
// per step to SIRIEL_DUMP_DIR so behaviour is diffable without a display.
//
// Once a module is ported to Rust, the driver code here is UNCHANGED — the
// engine behaves the same, only the symbols behind it changed. That is the
// whole point of the experiment.

use std::os::raw::c_int;
use std::path::PathBuf;

mod ffi;
mod modules;

use ffi::*;

/// A scripted key press fired after `after_steps` engine steps.
struct KeyEvent {
    after_steps: u64,
    key: u16,
}

fn main() {
    // The C engine loads its data (g_input_file = "MAIN.DAT", the game disk
    // SIRIEL35.DAT, SIRIEL3.CFG, ...) by RELATIVE name via fopen(), so it must
    // run from the data directory. If we start from elsewhere, fopen() fails,
    // the palette block is memset to zero (datx.c load_palette_block) and every
    // frame is black. So chdir into the data dir BEFORE siriel_init().
    //   1. SIRIEL_DATA_DIR if set & non-empty
    //   2. else the sibling `data` symlink resolved from the binary location
    //   3. else the conventional ../siriel-c/data
    let data_dir = resolve_data_dir();
    if let Err(e) = std::env::set_current_dir(&data_dir) {
        panic!(
            "[siriel-rust] cannot chdir into data dir {:?}: {}\n\
                The C engine loads MAIN.DAT via a relative path, so it must run\n\
                from the data directory. Set SIRIEL_DATA_DIR to fix.",
            data_dir, e
        );
    }
    println!("[siriel-rust] chdir -> {:?}", data_dir);

    println!("[siriel-rust] init");
    unsafe { siriel_init() };

    // TEST-PROBE run-control env. MUST be read AFTER siriel_init(): siriel_init()
    // (through the raylib/audio init it triggers) mutates the process environment,
    // so an env::var() call made BEFORE init returns Err for values set on the
    // command line.
    let dump_dir = std::env::var("SIRIEL_DUMP_DIR")
        .ok()
        .filter(|s| !s.is_empty());
    let probe_vb_dir = std::env::var("SIRNEL_VB_DUMP")
        .ok()
        .filter(|s| !s.is_empty());
    let auto_run = std::env::var("SIRNEL_AUTO_RUN").is_ok();
    let max_steps: u64 = std::env::var("SIRNEL_MAX_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1200);
    let step_ms: u64 = std::env::var("SIRNEL_STEP_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    // Scripted input for auto-run: get off the boot menu and into a game.
    // (No auto-run => engine idles at the boot menu, which is fine for
    // dumping menu frames.)
    let script: Vec<KeyEvent> = if auto_run {
        vec![
            KeyEvent {
                after_steps: 5,
                key: KEY_DOWN,
            },
            KeyEvent {
                after_steps: 10,
                key: KEY_DOWN,
            },
            KeyEvent {
                after_steps: 15,
                key: KEY_ENTER,
            },
        ]
    } else {
        vec![]
    };
    let mut next_idx = 0;

    let mut g_clock: i64 = 0;
    let mut step: u64 = 0;
    let mut last_state: c_int = -1;

    loop {
        // Fire scripted keys at their step.
        if next_idx < script.len() && step >= script[next_idx].after_steps {
            unsafe { siriel_press_key(script[next_idx].key) };
            println!(
                "[siriel-rust] step={:>4} feed key=0x{:04x}",
                step, script[next_idx].key
            );
            next_idx += 1;
        }

        // Engine tick — same order as siriel_window.c: clock, then step.
        g_clock += 77;
        unsafe { siriel_set_clock(g_clock as c_int) };
        unsafe { siriel_step() };

        let state = unsafe { siriel_state() };
        if state != last_state {
            println!("[siriel-rust] step={:>4} state={}", step, state);
            last_state = state;
        }

        // Dump the framebuffer as a PPM (P6, 640x480, 24-bit RGB).
        if let Some(ref dir) = dump_dir {
            let buf = unsafe { std::slice::from_raw_parts(siriel_framebuffer(), FB_BYTES) };
            let path: PathBuf = [dir.as_str(), &format!("frame_{:04}.ppm", step)]
                .iter()
                .collect();
            let ppm = build_ppm(buf);
            if let Err(e) = std::fs::write(&path, ppm) {
                eprintln!("[dump] FAILED {:?}: {}", path, e);
            }
        }

        // TEST-PROBE: copy the engine's whole 8-bit back buffer + ^te table out
        // for all-C vs full-RUST diffing (load235 render-gap oracle).  Gated by
        // SIRIEL_VB_DUMP=<dir>; behaviour is otherwise unchanged.
        if let Some(ref pdir) = probe_vb_dir {
            dump_probe(pdir, step, state);
        }

        // Terminal state 9 (quit from main menu) ends the run.
        if state == 9 {
            println!("[siriel-rust] engine done (state=9) at step={}", step);
            break;
        }
        if step >= max_steps {
            println!(
                "[siriel-rust] reached max_steps={} at state={}",
                max_steps, state
            );
            break;
        }

        step += 1;
        if step_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(step_ms));
        }
    }

    unsafe { siriel_shutdown() };
    println!("[siriel-rust] exit 0 after {} steps", step);
}

/// Where the C engine expects to be run from (it loads MAIN.DAT via a
/// relative path). Precedence: SIRIEL_DATA_DIR > sibling `data` symlink
/// resolved from the binary location > ../siriel-c/data.
fn resolve_data_dir() -> std::path::PathBuf {
    if let Ok(s) = std::env::var("SIRIEL_DATA_DIR") {
        if !s.is_empty() {
            return std::path::PathBuf::from(s);
        }
    }
    // Resolve the `data` symlink relative to the binary, not the cwd, so the
    // driver works no matter where it is launched from.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            // bin_dir = .../siriel-rust/target/debug ; go up to the project root.
            if let Some(root) = bin_dir.parent().and_then(|p| p.parent()) {
                if let Ok(target) = std::fs::read_link(root.join("data")) {
                    if target.is_absolute() {
                        return target;
                    }
                    // Relative symlink target -> resolve against the project root.
                    if let Some(t) = target.to_str() {
                        return root.join(t);
                    }
                }
            }
        }
    }
    std::path::PathBuf::from("../siriel-c/data")
}

/// Encode one 640x480x24 framebuffer as an uncompressed PPM3 byte vector.
fn build_ppm(fb: &[u8]) -> Vec<u8> {
    assert_eq!(fb.len(), FB_BYTES, "framebuffer size mismatch");
    let mut out = Vec::with_capacity(FB_BYTES + 16);
    out.extend_from_slice(b"P6\n640 480\n255\n");
    out.extend_from_slice(fb);
    out
}

/// TEST-PROBE: when SIRIEL_VB_DUMP=<dir> is set, copy the engine's whole 8-bit
/// back buffer (video_buffer), the ^te tile table (g_te), the whole stage
/// record (st -- covers st.mie AND st.stav), the object array (g_vec) and the
/// render-position globals (si_x/si_y/startx/starty/poloha/g_old_level/
/// g_miestnost/g_nahrane_veci) out of the C engine and write them to
/// <dir>/vb_{step:04}.bin, gte_, st_, palx_, gvec_ and rg_ files.  This lets
/// the load235 render-gap oracle diff the *render input* all-C vs full-RUST
/// byte-for-byte -- the pipeline that turns them into frame_rgb is 100% C and
/// byte-identical, so any divergence lives in these buffers.
/// Behaviour is unchanged when the env var is unset, so the driver stays the
/// "same working version" for both builds.
fn dump_probe(dir: &str, step: u64, state: c_int) {
    let mut vb = [0u8; VBUFSZ_PROBE];
    let mut gte = [0u8; G_TE_SIZE_PROBE];
    let mut st = [0u8; ST_SIZE_PROBE];
    let mut palx = [0u8; PALX_SIZE_PROBE];
    let mut gvec = [0u8; G_VEC_SIZE_PROBE];
    let mut rg = [0u8; RENDER_GS_SIZE_PROBE]; // now 37 B (step_count + es_state appended)
    let mut maze = [0u8; MAZE_SIZE_PROBE]; /* maze_bl_active + g_bl */
    // REVERT-TEST PROBE buffers (ar[] / g_frame).
    let mut ar_buf = [0u8; AR_SIZE_PROBE];
    let mut g_frame_buf = [0u8; G_FRAME_SIZE_PROBE];
    unsafe {
        cc_dbg_video_buffer_dump(vb.as_mut_ptr());
        cc_dbg_g_te_dump(gte.as_mut_ptr());
        cc_dbg_st_dump(st.as_mut_ptr());
        cc_dbg_palx_dump(palx.as_mut_ptr());
        cc_dbg_g_vec_dump(gvec.as_mut_ptr());
        cc_dbg_render_globals_dump(rg.as_mut_ptr());
        cc_dbg_maze_dump(maze.as_mut_ptr());
        cc_dbg_ar_dump(ar_buf.as_mut_ptr());
        cc_dbg_g_frame_dump(g_frame_buf.as_mut_ptr());
    }
    // TEST-PROBE: framebuffer mean (8-bit back-buffer index average).  A near-0
    // mean == black frame; a higher mean == the maze/level is painted.  The
    // driver is byte-identical in both build modes, so this trace is a fair
    // all-C vs full-RUST comparison of *when* each mode paints the scene.
    let sum: u64 = vb.iter().map(|&b| b as u64).sum();
    let vb_mean = sum as f64 / vb.len() as f64;
    {
        static mut FP: *mut std::fs::File = std::ptr::null_mut();
        unsafe {
            if FP.is_null() {
                let f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open("/tmp/engine_step.txt")
                    .unwrap();
                FP = Box::into_raw(Box::new(f)) as *mut std::fs::File;
            }
            let f = &mut *FP;
            use std::io::Write;
            let _ = writeln!(f, "step={:>4} state={} vb_mean={:.3}", step, state, vb_mean);
        }
    }
    let base = PathBuf::from(dir);
    let _ = std::fs::write(base.join(format!("vb_{:04}.bin", step)), &vb);
    let _ = std::fs::write(base.join(format!("gte_{:04}.bin", step)), &gte);
    let _ = std::fs::write(base.join(format!("st_{:04}.bin", step)), &st);
    let _ = std::fs::write(base.join(format!("palx_{:04}.bin", step)), &palx);
    let _ = std::fs::write(base.join(format!("gvec_{:04}.bin", step)), &gvec);
    let _ = std::fs::write(base.join(format!("rg_{:04}.bin", step)), &rg);
    let _ = std::fs::write(base.join(format!("maze_{:04}.bin", step)), &maze);
    // REVERT-TEST PROBE writes.
    let _ = std::fs::write(base.join(format!("ar_{:04}.bin", step)), &ar_buf);
    let _ = std::fs::write(base.join(format!("gframe_{:04}.bin", step)), &g_frame_buf);
}
