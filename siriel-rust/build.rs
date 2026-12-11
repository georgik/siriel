// build.rs — the whole experiment hinges on this one file.
//
// It compiles the C "reference baseline" into a static lib
// (target/ref/libsiriel_c_ref.a) using make_c_reflib.sh, then links it with
// the Rust code. The magic that makes iterative C->Rust replacement safe:
//
//   For every module named in $SIRIEL_RUST_MODULES (see build/modules.toml),
//   make_c_reflib.sh does NOT compile that C source. The Rust side is then
//   expected to export the same `#[no_mangle]` symbols. The linker picks the
//   Rust ones because the C object is simply absent — no duplicate-symbol
//   errors, and a bad port is a one-line revert of the manifest.
//
// build.rs itself has ZERO external crates: it only shells out to the shell
// script and relays the script's `cargo:` link directives back to the
// compiler. That keeps `cargo build` working fully offline.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    // Always (re)build the ref lib: make_c_reflib.sh is cheap and always
    // produces a fresh object, so `cargo build` after any src/c change works.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=make_c_reflib.sh");
    println!("cargo:rerun-if-changed=build/modules.toml");
    for f in ["csrc", "src"] {
        println!("cargo:rerun-if-changed={}", f);
    }

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());

    // Which modules are Rust (build/modules.toml). Emitted as `rust_<mod>`
    // cfgs for ALL builds — the bare-metal no_std proof gates the engine
    // modules exactly like the desktop build, so it needs these too.
    let modules = read_rust_modules(&manifest).join(",");
    for m in modules.split(',').filter(|s| !s.is_empty()) {
        println!("cargo:rustc-cfg=rust_{}", m);
    }

    // Bare-metal / no_std cross-build (the `no_std_proof` bin, e.g.
    // thumbv7em-none-eabihf): there is no C ref lib, no raylib and no host
    // link setup to do — the proof type-checks the Rust engine core only.
    // Skip the whole C/raylib machinery; the rust_* cfgs above are emitted.
    let target = env::var("TARGET").unwrap_or_default();
    if is_bare_metal(&target) {
        eprintln!(
            "[siriel-rust] bare-metal target `{}`: skipping C ref-lib + raylib (no_std proof build)",
            target
        );
        return;
    }

    let csrc = manifest.join("csrc");
    if !csrc.join("engine.c").exists() {
        panic!(
            "csrc/ does not contain the C baseline (engine.c missing).\n\
             Fix: run from siriel-c and `ln -sf ../siriel-c/src/c siriel-rust/csrc`,\n\
             or copy the C sources into csrc/ (see wiki/01-architecture.md)."
        );
    }

    // Sound backend. Default is "silent" (no ALSA / Raylib audio) so the
    // headless baseline builds and runs on any machine. The first port task
    // (wiki/02-sound-port.md) re-enables a real backend.
    let backend = env::var("SIRIEL_SOUND_BACKEND")
        .map(|v| v.trim().to_ascii_lowercase())
        .unwrap_or_else(|_| "silent".to_string());

    // Compile the ref lib FIRST so the archive exists before we decide
    // whether to link it. This shells out to make_c_reflib.sh, which skips the
    // C sources for any module now provided by Rust (see the manifest).
    let status = Command::new("/bin/bash")
        .args([
            "make_c_reflib.sh",
            csrc.to_str().unwrap(),
            &manifest.join("target/ref").to_str().unwrap(),
            &backend,
            &modules,
        ])
        .status()
        .expect("failed to run make_c_reflib.sh");
    assert!(
        status.success(),
        "make_c_reflib.sh failed (see its output above)"
    );

    // Emit link flags for the ref lib. We pass the archive as a DIRECT link
    // argument (not via rustc-link-dir/-lib): cargo has been observed to drop
    // both absolute and relative rustc-link-dir values in this toolchain,
    // which silently makes the linker fail to find the archive. Feeding the
    // absolute path to `cc` is robust across toolchains.
    let ref_a = manifest.join("target/ref/libsiriel_c_ref.a");
    // Only link the archive when it actually has members (else clang aborts
    // on "file is empty"); the zero-C build produces an empty archive.
    if ref_a.exists() && std::fs::metadata(&ref_a).map(|m| m.len()).unwrap_or(0) > 0 {
        println!("cargo:rustc-link-arg={}", ref_a.display());
    } else {
        eprintln!("[siriel-rust] ref lib empty/missing: skipping link-arg");
    }

    // Ensure the Raylib static archive exists (build from source if missing),
    // then link it. See ensure_raylib(). This makes the windowed build
    // self-contained and registers the CMake artifacts with `cargo clean`.
    ensure_raylib(&manifest);

    // Raylib (windowed driver: src/window.rs). Optional — the headless
    // `siriel-rust` binary builds fine without it, so only add the link args
    // when the archive is actually present (see third-party symlink).
    link_raylib(&manifest);

    // Relay any extra link directives the script prints on stdout (e.g.
    // `-lasound -lpthread` when ALSA is enabled).
    let out = Command::new("/bin/bash")
        .args([
            "make_c_reflib.sh",
            csrc.to_str().unwrap(),
            &manifest.join("target/ref").to_str().unwrap(),
            &backend,
            &modules,
        ])
        .output()
        .expect("failed to run make_c_reflib.sh (2)");
    for line in std::str::from_utf8(&out.stdout)
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("cargo:"))
    {
        println!("{}", line);
    }

    // A little human summary on stderr (cargo shows it). `modules` was
    // resolved above to the resolved, comma-separated list.
    eprintln!(
        "[siriel-rust] ref lib built. Rust modules = {:?}; backend = {}",
        modules
            .split(',')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>(),
        backend
    );
}

/// Ensure the Raylib static archive exists so the windowed driver can link it.
///
/// Raylib is a git submodule built via CMake. We build it *into* `target/`
/// (not into the submodule) so that plain `cargo clean` removes it and the
/// next `cargo build` self-heals by rebuilding from source. Keeping the
/// artifact inside the submodule made `cargo clean` a no-op for it -- that was
/// the exact footgun (a stale third-party `.a`) this replaces.
///
/// This only runs when the `raylib` feature is enabled
/// (`CARGO_FEATURE_RAYLIB`), so building the macroquad backend never pays for a
/// Raylib compile. Guarded on CMake availability and the submodule being
/// checked out, so a headless box without the submodule still builds the
/// headless / bin-only targets.
fn ensure_raylib(manifest: &Path) {
    // Only build Raylib when the feature is actually enabled.
    if env::var("CARGO_FEATURE_RAYLIB").is_err() {
        return;
    }

    // Raylib SOURCE root is third-party/ (the submodule is checked out there,
    // NOT at third-party/raylib). CMake output + the deployed archive live
    // under target/raylib/ so `cargo clean` wipes them.
    let raylib_src = manifest.join("third-party"); // has CMakeLists.txt + src/
    let raylib_out = manifest.join("target").join("raylib");
    let cmake_build = raylib_out.join("_cmbuild");
    let built_a = cmake_build.join("raylib").join("libraylib.a");
    let deployed_a = raylib_out.join("libraylib.a");

    // Already built? Nothing to do (incremental builds skip the heavy cmake).
    if deployed_a.exists() && std::fs::metadata(&deployed_a).map(|m| m.len()).unwrap_or(0) > 0 {
        return;
    }

    // Headless box without the submodule: leave it missing so the bins link
    // without Raylib (the pre-integration behaviour we preserve).
    if !raylib_src.join("CMakeLists.txt").exists() {
        eprintln!(
            "[siriel-rust] raylib submodule missing ({}): skipping Raylib build",
            raylib_src.join("CMakeLists.txt").display()
        );
        return;
    }

    if !command_exists("cmake") {
        eprintln!("[siriel-rust] cmake not found: skipping Raylib build");
        return;
    }

    eprintln!(
        "[siriel-rust] Raylib archive missing: building from source -> {}",
        deployed_a.display()
    );
    if !cmake_build.exists() {
        let _ = std::fs::create_dir_all(&cmake_build);
    }

    // cmake configure -- out-of-source build: source is third-party/, the
    // build dir is target/raylib/_cmbuild (so `cargo clean` removes it).
    let cfg = Command::new("cmake")
        .arg(raylib_src.as_os_str())
        .arg("-DCMAKE_BUILD_TYPE=Release")
        .current_dir(&cmake_build)
        .status();
    if let Ok(s) = cfg {
        if !s.success() {
            panic!("raylib: `cmake` configure failed (see its output above)");
        }
    } else {
        panic!("raylib: failed to spawn `cmake` configure");
    }

    // cmake build --target raylib (GLFW is merged into libraylib.a as an
    // object library, so building just the `raylib` target is enough).
    let jobs = num_cpus();
    let build = Command::new("cmake")
        .arg("--build")
        .arg(cmake_build.as_os_str())
        .arg("--target")
        .arg("raylib")
        .arg(format!("-j{jobs}"))
        .current_dir(&cmake_build)
        .status();
    if let Ok(s) = build {
        if !s.success() {
            panic!("raylib: `cmake --build --target raylib` failed (see its output above)");
        }
    } else {
        panic!("raylib: failed to spawn `cmake --build`");
    }

    // Copy the native archive to the deployed location where build.rs links it.
    if !built_a.exists() {
        panic!("raylib: build did not produce {}", built_a.display());
    }
    if let Err(e) = std::fs::copy(&built_a, &deployed_a) {
        panic!(
            "raylib: failed to copy {} -> {}: {}",
            built_a.display(),
            deployed_a.display(),
            e
        );
    }
    eprintln!("[siriel-rust] Raylib built: {}", deployed_a.display());
}

/// Whether an executable `cmd` is on PATH (best-effort; ignores output).
fn command_exists(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

/// Parallel job count for `cmake --build -j`.
fn num_cpus() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

/// Link Raylib for the windowed driver, if its static archive is available.
/// Mirrors the platform link flags in siriel-c/build/build_window_c.sh.
///
/// Gated on the `raylib` Cargo feature (not just on the archive existing): the
/// archive lives at the *shared* `target/raylib/` (cross-target), so a stale
/// macOS archive from a `siriel-window` build is visible to a `macroquad` /
/// `wasm32` build. Feeding that archive (or macOS `-framework` / `-lm` /
/// `-lpthread`) to the wasm linker (`rust-lld`) fails, so we must only link it
/// when the `raylib` feature is actually enabled.
fn link_raylib(manifest: &Path) {
    // Only link raylib when the `raylib` feature is enabled. Without it the
    // windowed driver being built is the macroquad one (or the headless one),
    // which must NOT pull in the macOS raylib archive or its frameworks.
    if env::var("CARGO_FEATURE_RAYLIB").is_err() {
        return;
    }

    // The deployed archive lives under target/raylib/ (see ensure_raylib), so
    // `cargo clean` removes it and the next build self-heals. Direct .a
    // link-arg (same robustness rationale as the ref lib above).
    let raylib_a = manifest.join("target").join("raylib").join("libraylib.a");
    if !raylib_a.exists() {
        return; // raylib feature off / not built yet: link without it
    }

    // Pass the native archive as a DIRECT link argument (not via
    // rustc-link-dir/-lib): cargo has been observed to drop rustc-link-dir
    // values in this toolchain, which silently makes the linker fail to find
    // the archive. Feeding the absolute path to `cc` is robust across
    // toolchains -- same rationale as the ref lib above. Emitted
    // unconditionally (like the ref lib) so the archive reaches the linker on
    // every platform, not just macOS.
    println!("cargo:rustc-link-arg={}", raylib_a.display());

    #[cfg(target_os = "macos")]
    {
        // `-framework` must reach the linker as TWO separate argv entries
        // (`-framework` then the name); a single `-framework OpenGL` string is
        // rejected by clang. So emit them as distinct link args.
        for fw in ["OpenGL", "Cocoa", "IOKit", "CoreVideo", "QuartzCore"] {
            println!("cargo:rustc-link-arg=-framework");
            println!("cargo:rustc-link-arg={}", fw);
        }
        // Raylib AUDIO (the sound module's Raylib backend: InitAudioDevice /
        // LoadAudioStream / UpdateAudioStream) needs the Core Audio stack.
        // These are the SAME three frameworks build_merged.sh links on
        // Darwin (siriel-c/build/build_merged.sh) — without them the Raylib
        // audio symbols are undefined and the link fails.
        for fw in ["AudioToolbox", "AudioUnit", "CoreAudio"] {
            println!("cargo:rustc-link-arg=-framework");
            println!("cargo:rustc-link-arg={}", fw);
        }
        // Raylib needs libm + pthread (matched to build_window_c.sh).
        println!("cargo:rustc-link-arg=-lm");
        println!("cargo:rustc-link-arg=-lpthread");
    }
}

/// True for bare-metal `no_std` cross targets — the OS field of the triple is
/// `none` (e.g. `thumbv7em-none-eabihf`, `riscv32imac-unknown-none-elf`,
/// `armv7a-none-eabi`). Those builds are the no_std compile proof: they must
/// not pull in the C ref lib, raylib or host link flags. Host targets
/// (`*-apple-darwin`, `*-pc-windows-*`, …) and `wasm32-unknown-unknown`
/// return false — they keep the full C/raylib machinery.
fn is_bare_metal(target: &str) -> bool {
    target.contains("-none-")
}

/// Which module basenames (datx, sound, flic, …) are implemented in Rust.
/// Override with $SIRIEL_RUST_MODULES=sound,datx ; else read the manifest.
fn read_rust_modules(manifest: &Path) -> Vec<String> {
    if let Ok(s) = env::var("SIRIEL_RUST_MODULES") {
        return s
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    let p = manifest.join("build/modules.toml");
    if !p.exists() {
        return Vec::new();
    }
    let txt = fs::read_to_string(p).unwrap_or_default();
    txt.lines()
        .filter_map(|l| {
            let l = l.trim();
            if let Some(rest) = l.strip_prefix("rust = ") {
                // rust = ["sound", "datx"]
                let rest = rest.trim_start_matches('[').trim_end_matches(']');
                return Some(
                    rest.split(',')
                        .map(|s| s.trim().trim_matches('"').to_string())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(","),
                );
            }
            None
        })
        .flat_map(|s| {
            s.split(',')
                .map(|s| s.trim().to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}
