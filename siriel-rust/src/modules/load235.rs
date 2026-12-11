//! load235 — port of `siriel-c/src/c/load235.c` (the Siriel 3.5 DATA-DISK /
//! LEVEL loader, a re-implementation of the Pascal unit LOAD235.PAS).
//!
//! This is the DAT/level loader: it makes the pure-C engine LOAD the game data
//! disk (SIRIEL35.DAT) exactly like the original Pascal. It owns:
//!   * the CONFIG keyword parser (`setup`) + `load_config` / `load_level_list`
//!     / `load_basic_config` -- the disk/level enumeration path;
//!   * `load_level_map` -- the per-level object ([Z/X/Y/V]) + grid ([MAPA/MAPX])
//!     + option ([MENO]/[OBR]/[INVISIBLE]/[START]/...) loader (LOAD235.PAS
//!     `load_predmet2`);
//!   * the `[TEXT]` / `[VEC]` name tables (`uloz_text_c` / `vatr_nazov_c`);
//!   * the `save_map` / `load_map` tile-grid scratch (`map_buf`);
//!   * the `vec^[]` object array (`g_vec`) and the run-loop game flags.
//!
//! FAITHFULNESS CONTRACT
//!   * The C `load235.c` is the reference. This port must produce the SAME
//!     bytes for the SAME inputs: same level objects, same MAPA grid, same
//!     g_vec contents, same g_cfg fields, same level enumeration. A wrong port
//!     shows up as a level that never loads, missing objects, or a black /
//!     wrong maze -- i.e. a frame-parity failure.
//!
//! ARCHITECTURE (Layer-3 "C owns globals -> Rust owns globals")
//!   * The build is MODULE-level: `rust=["load235"]` drops the ENTIRE
//!     load235.c from the ref lib, so ALL its exports AND all its owned globals
//!     must be provided by Rust (see build/modules.toml). Partial per-function
//!     enabling is impossible within this mechanism.
//!   * The still-C engine (engine.c), menu.c and game_menu.c link against these
//!     globals and exports BY NAME (via siriel.h externs). So the Rust side
//!     re-exports them as `#[no_mangle] pub static mut` / `pub extern "C" fn`.
//!   * The whole module is gated by `#![cfg(rust_load235)]`: when the module is
//!     still C, this file is inert and the C symbols win -- no duplicate
//!     symbols, and a bad port is a one-line revert of build/modules.toml.

#![cfg(rust_load235)]
#![allow(dead_code)]
#![allow(unused)]
#![allow(non_snake_case)]
#![allow(non_camel_case_types)]

use core::ffi::CStr;
use core::ffi::{c_char, c_int, c_long, c_uint, c_ushort, c_void};
use core::ptr;

use crate::modules::sound::TConfig;

// ---------------------------------------------------------------------------
// Constants (mirror load235.c)
// ---------------------------------------------------------------------------
const MAXLEN: usize = 4096; /* load_level_list block buffer   */
const MAXLEN_LEVEL: usize = 32767; /* load_predmet2 maxbuf (32768)    */

// "CONFIG" DAT-block key.
//
// MUST be a byte-array const, NOT cstr!("CONFIG"). Rust packs string
// literals adjacently in .rodata without NUL separators between them, so
// CStr::from_ptr(cstr!("CONFIG")) over-reads "CONFIG" straight into the
// next literal ("VEC...") and find_block() looks for a bogus "CONFIGVE…"
// record that never exists. A const byte array keeps its trailing NUL.
// (c_strcmp / `==` are unaffected -- they compare by length/mismatch.)
const CONFIG_BLOCK_KEY: [u8; 7] = *b"CONFIG\0";
const basic_snd: c_int = 8; /* offset of extra replacement snd */
const NUM_OPT: usize = 66; /* option[1..66] CONFIG keywords   */
const MAX_TEXT_LINES: usize = 255; /* pocet_textov                    */
const TEXT_LEN: usize = 100; /* dlzka_textu                     */
const MAX_NAZOV: usize = 255; /* name-table index bound          */
const MAX_MAPS: usize = 64; /* map_buf maps                    */
const MIE_X: usize = 38; /* st.mie column bound (0..38)     */

// ---------------------------------------------------------------------------
// The module body is split across three contiguous part files, pasted here by
// `include!` so the whole thing stays ONE Rust module (item order is irrelevant
// inside a module -- no `pub`/full-path churn, byte-identical behaviour).
//
//   load235_p1.rs  header: consts, record replicas, extern block, the
//                  `macro_rules!` helpers, the GEO.PAS token extractors, and
//                  the C-string helpers.
//   load235_p2.rs  const tables, owned globals, private statics, the
//                  object-branch loaders (prirad/pridaj2), the CONFIG parser,
//                  and the level-block/field helpers.
//   load235_p3.rs  [TEXT]/[VEC] tables, the big load_level_map(), and
//                  save_map / load_map.
//
// This is exactly the l235_p1/p2/p3 layout the original file was concatenated
// from (see the "Part N" seams in each file). The whole module is still gated
// by the `#![cfg(rust_load235)]` above: when load235 is still C, every part is
// inert and the C symbols win -- a bad port is a one-line revert of
// build/modules.toml.
// ---------------------------------------------------------------------------
include!("load235_p1.rs");
include!("load235_p2.rs");
include!("load235_p3.rs");

/// no_std/embedded boot helper: allocate a zeroed `g_levely` table and store
/// it in `g_levely`. On desktop engine.c callocs g_levely instead and never
/// calls this — the export is additive there (gated to the no_std feature so
/// the desktop build is untouched). Returns () so the private TLevels type
/// never leaks across the module boundary.
#[cfg(feature = "no_std")]
#[no_mangle]
pub unsafe extern "C" fn cc_levely_alloc() {
    let p = alloc::alloc::alloc_zeroed(core::alloc::Layout::new::<TLevels>()) as *mut TLevels;
    ptr::addr_of_mut!(g_levely).write(p);
}

/// no_std/embedded: number of levels in `g_levely` (0 when unallocated or
/// empty). Read-only reporting accessor for the embedded boot log — the
/// desktop engine reads g_levely directly. Additive, no_std-gated.
#[cfg(feature = "no_std")]
pub fn levely_count() -> u16 {
    unsafe {
        let lp = ptr::addr_of!(g_levely).read();
        if lp.is_null() {
            0
        } else {
            (*lp).pocet
        }
    }
}

/// no_std/embedded: the i-th level's on-screen name (NUL-trimmed), or empty.
/// Additive, no_std-gated (reporting only).
#[cfg(feature = "no_std")]
pub fn levely_name(i: usize) -> &'static [u8] {
    unsafe {
        let lp = ptr::addr_of!(g_levely).read();
        if lp.is_null() || i >= 19 {
            return &[];
        }
        let lev = &(*lp).lev[i];
        let mut end = 0;
        while end < lev.meno.len() && lev.meno[end] != 0 {
            end += 1;
        }
        core::slice::from_raw_parts(lev.meno.as_ptr(), end)
    }
}

// ---------------------------------------------------------------------------
// TEST HOOKS (ported from load235.c).
//
// The C engine ships two tiny debug hooks the `inventory_check` harness links
// against so it can drive the `pouzi_predmet` ([TEXT]) dialog directly. They
// live in load235.c (lines ~974 / ~986) and MUST also be exported by the Rust
// port, or the full-RUST set fails to link (`_cc_dbg_dump_text` /
// `_cc_dbg_pp_set_inf7` undefined). Both are 1:1 ports of the C bodies.
// ---------------------------------------------------------------------------

// cc_dbg_dump_text -- TEST HOOK: print the [TEXT]=n,<script> buffers so a
// harness can pick a non-empty index to feed into pouzi_predmet (inf7).
// Faithful to the C: iterate index 1..=MAX_TEXT_LINES and print any whose
// first byte is non-zero (C's `if (g_text[n][0])` + `fprintf("%s")`).
#[no_mangle]
pub extern "C" fn cc_dbg_dump_text() {
    // TEST HOOK: dumps the [TEXT]=n,<script> buffers to stderr. Under no_std /
    // bare-metal there is no stderr console, so the dump is a no-op until a
    // debug-output backend lands (Phase 5). Desktop behaviour is
    // byte-for-byte unchanged — the hook is harness-only, never runs in the
    // engine step loop, so parity is unaffected.
    #[cfg(not(feature = "no_std"))]
    {
        for n in 1..=MAX_TEXT_LINES {
            unsafe {
                let row = &(*ptr::addr_of_mut!(g_text))[n as usize];
                if row[0] != 0 {
                    // C's %s prints up to the first NUL; mirror that exactly.
                    let end = row.iter().position(|&b| b == 0).unwrap_or(TEXT_LEN);
                    let s = core::str::from_utf8(&row[..end]).unwrap_or("");
                    eprintln!("[DBG-TEXT]   [{:03}] '{}'", n, s);
                }
            }
        }
    }
    #[cfg(feature = "no_std")]
    {
        // no stderr console on bare-metal: nothing to dump.
    }
}

// cc_dbg_pp_set_inf7 -- TEST HOOK: force object `num` to show [TEXT] buffer
// `inf7`, so the stepable pouzi_predmet dialog can be exercised directly.
// Faithful to the C: only act when 1 <= num <= g_nahrane_veci.
#[no_mangle]
pub extern "C" fn cc_dbg_pp_set_inf7(num: c_ushort, inf7: c_ushort) {
    unsafe {
        // Read g_nahrane_veci inside unsafe (it is a `static mut`), then write
        // g_vec[<num>].inf7 -- both are mutable-static accesses, like the C.
        let n = *ptr::addr_of!(g_nahrane_veci);
        if num >= 1 && (num as usize) <= n as usize {
            (*ptr::addr_of_mut!(g_vec))[num as usize].inf7 = inf7;
        }
    }
}
