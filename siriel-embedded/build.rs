fn main() {
    linker_be_nice();
    // make sure linkall.x is the last linker script (otherwise might cause problems with flip-link)
    println!("cargo:rustc-link-arg=-Tlinkall.x");

    // PSRAM placement for the engine statics (~2 MB .siriel.bss — the
    // ESP32-S31 internal RAM is only ~442 KB). Additive fragment: defines
    // the PSRAM MEMORY region + the .siriel_bss output section; the linker
    // merges it with linkall.x. See siriel-psram.x.
    println!("cargo:rerun-if-changed=siriel-psram.x");
    // DAT files: no longer baked into the app image. They live in the flash
    // DATA partition (0x400000, 2 MB) and are streamed into PSRAM at boot by
    // flash_dat::init(). build.rs regenerates the partition image
    // (target/siriel-data.bin) whenever the DATs change, so the esp-emu test
    // and the one-shot `espbrew flash --data` always use fresh data.
    //
    // The DAT storage location is defined ONCE, in the repo-root `data_dir`
    // pointer file (one line: the directory holding MAIN.DAT + SIRIEL35.DAT,
    // relative to the repo root — e.g. `siriel-3.5-dos/BIN`, the original
    // DOS distribution). $SIRIEL_DATA_DIR overrides it for a one-off build.
    // To move the storage, edit that single file.
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let dat_dir = resolve_dat_dir(&manifest_dir);
    let main_dat = dat_dir.join("MAIN.DAT");
    let siriel_dat = dat_dir.join("SIRIEL35.DAT");
    println!("cargo:rerun-if-changed={}", main_dat.display());
    println!("cargo:rerun-if-changed={}", siriel_dat.display());
    if let Err(e) = write_data_image(&main_dat, &siriel_dat, &manifest_dir) {
        println!("cargo:warning=data image generation failed: {}", e);
    }
    println!(
        "cargo:rustc-link-arg=-T{}/siriel-psram.x",
        std::env::var("CARGO_MANIFEST_DIR").unwrap()
    );
}

/// Resolve the directory holding MAIN.DAT + SIRIEL35.DAT.
///
/// Precedence: $SIRIEL_DATA_DIR > the repo-root `data_dir` pointer file (the
/// single source of truth; path relative to the repo root). Panics with a
/// clear message when neither is available, so a missing pointer file fails
/// the build loudly instead of silently baking a stale image.
fn resolve_dat_dir(manifest_dir: &str) -> std::path::PathBuf {
    if let Ok(s) = std::env::var("SIRIEL_DATA_DIR") {
        if !s.trim().is_empty() {
            return std::path::PathBuf::from(s.trim());
        }
    }
    let repo_root = std::path::Path::new(manifest_dir)
        .parent()
        .expect("manifest dir has a parent");
    let conf_path = repo_root.join("data_dir");
    let conf = std::fs::read_to_string(&conf_path).unwrap_or_else(|e| {
        panic!(
            "cannot read the data_dir pointer file {}:{}\n\
             Create it with one line — the directory holding MAIN.DAT + \
             SIRIEL35.DAT, relative to the repo root (e.g. `siriel-3.5-dos/BIN`) \
             — or set $SIRIEL_DATA_DIR for a one-off build.",
            conf_path.display(),
            e
        )
    });
    let rel = conf
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .unwrap_or_else(|| {
            panic!(
                "{} has no data-dir line (only comments?)",
                conf_path.display()
            )
        });
    repo_root.join(rel)
}

/// Generate the flash DATA-partition image (2 MB, 0xFF-filled):
///   +0x000000  MAIN.DAT      (256 KB slot)
///   +0x040000  SIRIEL35.DAT  (1.75 MB slot)
/// The slots exactly tile the 2 MB partition — must stay in lockstep with
/// src/bin/flash_dat.rs (MAIN_DAT_OFFSET / SIRIEL35_DAT_OFFSET) and espbrew's
/// `DataPartitionOffset` / `DataPartitionSize`. Written to OUT_DIR and to a
/// stable `siriel-data.bin` next to the manifest for `espbrew flash --data`
/// and the esp-emu merged-image assembly (run-emu.sh).
fn write_data_image(
    main_dat: &std::path::Path,
    siriel_dat: &std::path::Path,
    manifest_dir: &str,
) -> std::io::Result<()> {
    const PART_SIZE: usize = 0x200000; // 2 MB — espbrew DataPartitionSize
    const SIRIEL_SLOT: usize = 0x40000; // 256 KB — MAIN.DAT slot

    let mut img = vec![0xFFu8; PART_SIZE];

    let main = std::fs::read(main_dat)?;
    if main.len() > SIRIEL_SLOT {
        panic!(
            "MAIN.DAT ({} B) exceeds its {} B slot in the data partition",
            main.len(),
            SIRIEL_SLOT
        );
    }
    img[0..main.len()].copy_from_slice(&main);

    let siriel = std::fs::read(siriel_dat)?;
    if siriel.len() > PART_SIZE - SIRIEL_SLOT {
        panic!(
            "SIRIEL35.DAT ({} B) exceeds its {} B slot in the data partition",
            siriel.len(),
            PART_SIZE - SIRIEL_SLOT
        );
    }
    img[SIRIEL_SLOT..SIRIEL_SLOT + siriel.len()].copy_from_slice(&siriel);

    let out_dir = std::env::var("OUT_DIR").unwrap();
    std::fs::write(std::path::Path::new(&out_dir).join("siriel-data.bin"), &img)?;
    std::fs::write(
        std::path::Path::new(manifest_dir).join("siriel-data.bin"),
        &img,
    )?;
    // Informational only (visible with `cargo build -vv`); failures above
    // use cargo:warning so they surface in normal builds.
    println!(
        "data partition image written: {} bytes (MAIN.DAT {} B @ +0, SIRIEL35.DAT {} B @ +0x40000)",
        img.len(),
        main.len(),
        siriel.len()
    );
    Ok(())
}

fn linker_be_nice() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 {
        let kind = &args[1];
        let what = &args[2];

        match kind.as_str() {
            "undefined-symbol" => match what.as_str() {
                what if what.starts_with("_defmt_") => {
                    eprintln!();
                    eprintln!(
                        "💡 `defmt` not found - make sure `defmt.x` is added as a linker script and you have included `use defmt_rtt as _;`"
                    );
                    eprintln!();
                }
                "_stack_start" => {
                    eprintln!();
                    eprintln!("💡 Is the linker script `linkall.x` missing?");
                    eprintln!();
                }
                what if what.starts_with("esp_rtos_") => {
                    eprintln!();
                    eprintln!(
                        "💡 `esp-radio` has no scheduler enabled. Make sure you have initialized `esp-rtos` or provided an external scheduler."
                    );
                    eprintln!();
                }
                "embedded_test_linker_file_not_added_to_rustflags" => {
                    eprintln!();
                    eprintln!(
                        "💡 `embedded-test` not found - make sure `embedded-test.x` is added as a linker script for tests"
                    );
                    eprintln!();
                }
                "free"
                | "malloc"
                | "calloc"
                | "get_free_internal_heap_size"
                | "malloc_internal"
                | "realloc_internal"
                | "calloc_internal"
                | "free_internal" => {
                    eprintln!();
                    eprintln!(
                        "💡 Did you forget the `esp-alloc` dependency or didn't enable the `compat` feature on it?"
                    );
                    eprintln!();
                }
                _ => (),
            },
            // we don't have anything helpful for "missing-lib" yet
            _ => {
                std::process::exit(1);
            }
        }

        std::process::exit(0);
    }

    println!(
        "cargo:rustc-link-arg=--error-handling-script={}",
        std::env::current_exe().unwrap().display()
    );
}
