//! level_menu — embedded driver for the SHARED level selector (engine state
//! 12, `siriel_rust::modules::game_menu_select_level`).
//!
//! This is the second menu: after the intro menu commits on "Game", the
//! embedded app enters the level selector — the SAME Rust module the desktop
//! engine drives (faithful port of GAME.INC select_level_init/step).
//!
//! Since the engine_cc migration (2026-12-10) the fb/menu seam lives in the
//! REAL engine module (`siriel_rust::modules::engine_cc`: fb_vfill/fb_vstr/
//! cc_draw_menu_frame/engine_last_key/…) instead of the old menu_fb.rs port,
//! and input flows through the engine's own `g_step_key` (the run loop moves
//! pending_key → g_step_key per step; the selector consumes one key per
//! select_level_step() call, so the driver writes g_step_key directly and
//! clears it after the step).
//!
//! Boot sequence (`boot()`, once after flash_dat::init + load_assets):
//!   1. set the font metrics the shared font renderer reads (CharDX/CharDY/
//!      posuv — the FMOD "4096 8 16 0" header),
//!   2. register the PSRAM DAT copies with the no_std datx seam,
//!   3. allocate + populate `g_levely` through the shared load235 path
//!      (`cc_levely_alloc` + `load_level_list("SIRIEL35.DAT")`),
//!   4. decode the GLIST menu-box block into the `g_frame` tile table
//!      (`engine_cc::cc_load_frame` — reads g_input_file = "MAIN.DAT"),
//!   5. set the game-DAT pointer (SIRIEL35.DAT) + SCAN reveal-window defaults
//!      explicitly (the no_std scan_disks path is unreliable — see the inline
//!      comment in boot()),
//!   6. run the gameplay asset boot the engine's state 0 performs on desktop:
//!      cc_load_pohyby (ar[] from GZAL/MAIN.DAT) + cc_load_anim (anim[] from
//!      GANIM/SIRIEL35.DAT) + load_anim_def (anx[]).
//!
//! Runtime flow:
//!   `enter()`  → select_level_init() paints the box + level list into
//!                video_buffer (the render loop then blits WITHOUT calling
//!                game_menu::menu_render — the selector owns the buffer).
//!   `step(a)`  → map a MenuAction to its DOS key word, write it to
//!                g_step_key, run ONE select_level_step(), clear g_step_key.
//!   `done()` / `result()` → poll select_level_done() / select_level_result()
//!                (result 0 = BACK/ESC, 1..pocet-1 = level).

use esp_println::println;
use siriel_rust::modules::{
    datx_no_std, engine_cc, engine_globals, game_menu_password, game_menu_select_level, load235,
};

use crate::game_menu::MenuAction;

/// Boot-time engine-data init (see module header). Logs the level count +
/// names so the boot log witnesses the shared load235 path working.
pub fn boot() {
    // 1. Font metrics — engine_cc::font_draw_str reads these globals. The FMOD
    //    header is "4096 8 16 0" (game_menu.rs FMOD_HDR_OFFSET sanity-checks
    //    it at load time): 8x16 glyphs, startchar 0.
    unsafe {
        engine_globals::CharDX = 8;
        engine_globals::CharDY = 16;
        engine_globals::posuv = 0;
    }

    // 2. Register the PSRAM DAT copies with the no_std datx seam (engine_cc's
    //    dat_load_array/dat_block_size + load235's externs resolve to
    //    datx_no_std).
    if let Some(main) = crate::flash_dat::dat_bytes("MAIN.DAT") {
        datx_no_std::register_dat("MAIN.DAT", main);
    }
    if let Some(s35) = crate::flash_dat::dat_bytes("SIRIEL35.DAT") {
        datx_no_std::register_dat("SIRIEL35.DAT", s35);
    }

    // 3. Allocate + populate the level table through the SHARED load235 path.
    unsafe {
        load235::cc_levely_alloc();
        load235::load_level_list(b"SIRIEL35.DAT\0".as_ptr() as *const core::ffi::c_char);
    }
    let n = load235::levely_count();
    println!("level selector: {} level(s) in g_levely", n);
    for i in 0..n.min(19) as usize {
        let name = load235::levely_name(i as usize);
        println!(
            "  level {}: {:?}",
            i + 1,
            core::str::from_utf8(name).unwrap_or("?")
        );
    }

    // 4. GLIST menu-box frame -> g_frame tile table (cc_draw_menu_frame reads
    //    it). The shared engine_cc::cc_load_frame decodes it from g_input_file
    //    (= "MAIN.DAT", load235_p2's initial value) via the datx seam + the
    //    engine's own GIF decoder.
    unsafe {
        engine_cc::cc_load_frame();
    }
    let (sx, sy, fill) = unsafe {
        (
            engine_globals::g_frame_sx,
            engine_globals::g_frame_sy,
            engine_globals::g_frame_fill,
        )
    };
    if sx > 0 && sy > 0 {
        println!("GLIST frame: sx={} sy={} fill={}", sx, sy, fill);
    } else {
        println!("WARNING: GLIST frame not loaded (g_frame_sx/sy == 0)");
    }

    // 5. Game-DAT pointer + SCAN reveal-window defaults. On desktop these are
    //    set by load_basic_config() (engine state 0) via scan_disks(); under
    //    no_std the scan is unreliable (scan_disks uppercases pattern+name, so
    //    "*.dat" and "*.DAT" both match every registered DAT and MAIN.DAT —
    //    registered first — would win data_disks[1], pointing g_level_dat at
    //    the WRONG disk). Set them explicitly: the game DAT is SIRIEL35.DAT
    //    (the level map M1..M12 + TEXTURA/VECI/ANIM blocks live there).
    static LEVEL_DAT_NAME: [core::ffi::c_char; 13] = [
        b'S' as core::ffi::c_char,
        b'I' as core::ffi::c_char,
        b'R' as core::ffi::c_char,
        b'I' as core::ffi::c_char,
        b'E' as core::ffi::c_char,
        b'L' as core::ffi::c_char,
        b'3' as core::ffi::c_char,
        b'5' as core::ffi::c_char,
        b'.' as core::ffi::c_char,
        b'D' as core::ffi::c_char,
        b'A' as core::ffi::c_char,
        b'T' as core::ffi::c_char,
        0,
    ];
    unsafe {
        core::ptr::addr_of_mut!(load235::g_level_dat).write(LEVEL_DAT_NAME.as_ptr());
        let cfg = core::ptr::addr_of_mut!(load235::g_cfg).as_mut().unwrap();
        cfg.scan_x1 = 1;
        cfg.scan_x2 = 2;
        cfg.scan_y1 = 1;
        cfg.scan_y2 = 1;
    }

    // Diagnostic witness: setup() (driven by load_level_list above) should have
    // populated the CONFIG fields the gameplay loaders read. A non-zero first
    // byte means the field was filled from the SIRIEL35.DAT CONFIG block
    // ([ANIM]=>GANIM, [TEXTURA]=>GTEXT, [VECI]=>GVECI); 0 means it is unset and
    // the corresponding loader (cc_load_anim / cc_load_texture / cc_load_veci)
    // would be a no-op.
    unsafe {
        let cfg = core::ptr::addr_of!(load235::g_cfg).as_ref().unwrap();
        println!(
            "cfg: anim[0]={} textura[0]={} veci[0]={} fli_abile={}",
            cfg.anim_file[0], cfg.textura[0], cfg.veci[0], cfg.fli_abile
        );
    }

    // 6. Gameplay asset boot — the loads engine state 0 performs on desktop
    //    (cc_load_pohyby / cc_load_anim / load_anim_def), so state 21's map
    //    render has everything it draws with:
    //      * cc_load_pohyby -> ar[]  the character sheet (GZAL from MAIN.DAT,
    //        via g_input_file; resx/resy default 16x16).
    //      * cc_load_anim   -> anim[] the animation sprite sheet (GANIM from
    //        g_level_dat via cfg.anim_file, which load_level_list -> setup()
    //        filled from the CONFIG block's [ANIM] line).
    //      * load_anim_def  -> anx[]  per-object anim-cell base (anx[fm]=fm*4).
    //    (palx/fontik are already loaded by game_menu::load_assets; g_frame by
    //    cc_load_frame above; g_levely/g_cfg by load_level_list above.)
    unsafe {
        engine_cc::cc_load_pohyby();
        engine_cc::cc_load_anim();
        engine_cc::load_anim_def();
    }
    println!("engine boot: pohyby(ar) + anim + anim_def loaded; g_level_dat=SIRIEL35.DAT");
}

/// Arm the engine for GAMEPLAY at `level` (1-based selector result): the next
/// engine_step_core() runs state 21, whose load block (level_loaded_for guard)
/// loads the level map + textures + items and renders it with draw_state(21).
///
/// This bypasses the desktop path (state 12 selector -> level_needs_password
/// sets g_old_level -> state 30 briefing -> state 21). The embedded driver keeps
/// its hand-rolled menus for navigation and arms state 21 directly here.
///
/// PRECONDITION: level_menu::boot() has run (g_level_dat + g_levely + g_cfg +
/// pohyby/anim loaded).
pub fn arm_gameplay(level: u8) {
    unsafe {
        // Which level to load (state 21 reads g_levely->lev[g_old_level].subor).
        core::ptr::addr_of_mut!(load235::g_old_level).write(level);
        // Force the state-21 load block to (re)load: it fires when
        // g_old_level != level_loaded_for.
        core::ptr::addr_of_mut!(engine_globals::level_loaded_for).write(0);
        // Run the gameplay state; skip boot (state 0) — boot setup is done.
        core::ptr::addr_of_mut!(engine_globals::es_state).write(21);
        core::ptr::addr_of_mut!(engine_globals::boot_done).write(1);
        // No FLI intro animation on this path (g_flic_playing stays 0); clear
        // the done flag + generation counter for a clean entry.
        core::ptr::addr_of_mut!(engine_globals::g_flic_playing).write(0);
        core::ptr::addr_of_mut!(engine_globals::g_flic_done).write(0);
        // `gen` is a reserved keyword in edition 2024 (this crate); the static
        // is named `gen` in the edition-2021 siriel-rust crate, so reference it
        // with the raw-identifier form.
        core::ptr::addr_of_mut!(engine_globals::r#gen).write(0);
        // Clear any stale input so the first gameplay step sees no key.
        // engine_step_core moves pending_key -> g_step_key at the top of each
        // step, so both must be clean.
        core::ptr::addr_of_mut!(engine_globals::pending_key).write(0);
        core::ptr::addr_of_mut!(engine_globals::g_step_key).write(0);
        core::ptr::addr_of_mut!(engine_globals::step_in_state).write(0);
    }
    println!("GAMEPLAY: armed state 21 for level {}", level);
}

/// Arm the engine's password-prompt state (24) for a password-protected level.
///
/// Mirrors [`arm_gameplay`] but enters state 24 (password_init / password_step,
/// the 'Enter password:' prompt) instead of state 21. The caller must have
/// already run `level_needs_password(level, ...)` — it sets `g_old_level` and
/// fills the module's `pw_password` with the upcased expected value. When the
/// password is confirmed the engine walks state 24 -> 30 (briefing) -> 21, and
/// the state-21 load block loads `g_old_level` (level_loaded_for is forced to 0
/// so the load fires). A wrong password / ESC walks state 24 -> 12, which the
/// render loop's `12 =>` arm turns into a re-entry of this embedded selector.
///
/// `password_reset()` clears pw_init/pw_done/pw_ok so the engine paints a fresh
/// prompt (state 24 calls password_init() only when password_init_done()==0).
pub fn arm_password(level: u8) {
    unsafe {
        // Which level to load once the password is confirmed (state 21 reads
        // g_levely->lev[g_old_level].subor). level_needs_password also writes
        // this, but write it here too so the entry is self-contained.
        core::ptr::addr_of_mut!(load235::g_old_level).write(level);
        // Force the state-21 load block to (re)load after the password is
        // confirmed: it fires when g_old_level != level_loaded_for.
        core::ptr::addr_of_mut!(engine_globals::level_loaded_for).write(0);
        // Run the password-prompt state; skip boot (state 0) — boot setup done.
        core::ptr::addr_of_mut!(engine_globals::es_state).write(24);
        core::ptr::addr_of_mut!(engine_globals::boot_done).write(1);
        // No FLI intro on this path; clear the done flag + generation counter.
        core::ptr::addr_of_mut!(engine_globals::g_flic_playing).write(0);
        core::ptr::addr_of_mut!(engine_globals::g_flic_done).write(0);
        core::ptr::addr_of_mut!(engine_globals::r#gen).write(0);
        // Clear any stale input so the first password step sees no key.
        core::ptr::addr_of_mut!(engine_globals::pending_key).write(0);
        core::ptr::addr_of_mut!(engine_globals::g_step_key).write(0);
        core::ptr::addr_of_mut!(engine_globals::step_in_state).write(0);
        // Fresh prompt: pw_init := false so state 24 calls password_init().
        game_menu_password::password_reset();
    }
    println!("PASSWORD: armed state 24 for level {}", level);
}

/// Enter the level selector: paint the box + list (select_level_init).
pub fn enter() {
    unsafe {
        game_menu_select_level::select_level_init();
    }
    println!("LEVEL MENU: entered (select_level_init painted)");
}

/// Map a menu action to its DOS key word (JXVAR.PAS encoding), feed it through
/// the engine's g_step_key input seam, and run ONE step. Returns true when the
/// selector committed (select_level_done()).
///
/// The engine run loop normally moves pending_key → g_step_key at the top of
/// each engine_step and the selector's engine_last_key() reads g_step_key
/// (non-consuming).  The driver calls select_level_step() directly, so it
/// writes g_step_key itself and clears it after the step — exactly one key per
/// step, matching the desktop semantics.
pub fn step(action: MenuAction) -> bool {
    let key: u16 = match action {
        MenuAction::Up => 0x4800,   // KB_UP1  (ArrowUp)
        MenuAction::Down => 0x5000, // KB_DOWN1 (ArrowDown)
        // The selector treats 0x4b00 as UP and 0x4d00 as DOWN (KB_UP2/KB_DOWN2,
        // the Ctrl-K/Ctrl-M pair — see game_menu_select_level.rs), so Left/Right
        // navigate the selector exactly like Up/Down.
        MenuAction::Left => 0x4b00,  // KB_UP2
        MenuAction::Right => 0x4d00, // KB_DOWN2
        MenuAction::Ok => 0x1c0d,
        MenuAction::Esc => 0x011b,
        // Hotkey jumps are inert in the level selector (vloz_jxmenu2 passes
        // k=0 for every item, same as desktop) — ignore.
        MenuAction::Hotkey(_) => {
            return unsafe { game_menu_select_level::select_level_done() != 0 };
        }
    };
    unsafe {
        core::ptr::addr_of_mut!(engine_globals::g_step_key).write(key);
        game_menu_select_level::select_level_step();
        core::ptr::addr_of_mut!(engine_globals::g_step_key).write(0);
        // Repaint pass: select_level_step() paints the list BEFORE it
        // processes the key (the desktop engine runs it every ~20 ms step, so
        // a move becomes visible on the NEXT step). The driver calls it once
        // per key event, so without this second key-less step the cursor move
        // would only become visible when the NEXT key event arrives (the
        // "keys lag one press behind" bug). A commit (Enter/ESC) sets
        // sl_done, and the second step returns immediately on that flag.
        game_menu_select_level::select_level_step();
    }
    unsafe { game_menu_select_level::select_level_done() != 0 }
}

/// The committed result: 0 = BACK/ESC, 1..pocet-1 = level index.
pub fn result() -> u8 {
    unsafe { game_menu_select_level::select_level_result() }
}

/// Reset the selector for a fresh entry (select_level_reset).
pub fn reset() {
    unsafe {
        game_menu_select_level::select_level_reset();
    }
}
