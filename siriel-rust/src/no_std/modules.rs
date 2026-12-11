//! modules.rs — the shared engine module tree compiled under `#![no_std]`:
//! the SAME sources the desktop engine runs, consumed by siriel-embedded
//! (and type-checked by `src/no_std_proof.rs`).
//!
//! The Tier 1 sources are pulled in verbatim by `#[path]` (their mechanical
//! `std::`→`core::` swaps already landed — zero behaviour change), together
//! with the real `engine_cc` run loop, `menu` and the game menus. IO backends
//! that don't exist on the target are replaced by no_std seams: datx_no_std
//! (DAT reads), sound_no_std (silent), menu_sync_shim (Mutex).
//!
//! KEEP-IN-SYNC: the one remaining replica — the `sound::TConfig` record —
//! must match `sound.rs` byte-for-byte in layout; the real sound module
//! (I2S backend) is a later phase.

// ---- real Tier 1 sources (mechanical core:: swaps already applied) --------
#[path = "../modules/engine_globals.rs"]
pub mod engine_globals;
#[path = "../modules/flic.rs"]
pub mod flic;
#[path = "../modules/game_menu_quit.rs"]
pub mod game_menu_quit;
#[path = "../modules/game_menu_select_level.rs"]
pub mod game_menu_select_level;
#[path = "../modules/load235.rs"]
pub mod load235;
#[path = "../modules/siriel_core.rs"]
pub mod siriel_core;

// gifdat — the shared no_std Jx1/GIF LZW image decoder (direct port of
// engine_cc's cc_draw_gif_block_dat with a block-bytes backend seam).
// Consumers: siriel-embedded glogo.rs (GLOGO logo + GTREEP menu background);
// desktop drivers can pull the same source via #[path] when they adopt it.
#[path = "../modules/gifdat.rs"]
pub mod gifdat;

// datx_no_std — the no_std DAT seam: provides the datx externs load235
// declares (dat_load_array / scan_disks / subor_exist + cc_set_start_pos),
// backed by DAT blobs the embedded boot registers from flash_dat's PSRAM
// copies. Makes the SHARED load235 level-list path work unchanged.
#[path = "datx_no_std.rs"]
pub mod datx_no_std;

// engine_cc — the MAIN GAME LOGIC (run loop + rendering + state machine,
// engine states 0..30). Tier 2: the run loop + rendering are
// portable byte math; the DBG_*/ENGINE_DEBUG/SIRIEL_AUTO_RUN harness hooks are
// cfg-gated out inside the module, format!/vec!/Vec come from alloc, and
// eprintln!/println! are inert no-ops (lib.rs crate-root shims under no_std).
// Its datx externs (dat_load_array/dat_block_size) are served by datx_no_std,
// its sound externs by sound_no_std, its load235/menu/select_level externs by
// the modules below.  This is what makes the SAME level-map rendering + game
// loop run on desktop and embedded (user direction 2026-12-10).
#[path = "../modules/engine_cc.rs"]
pub mod engine_cc;

// menu.rs — the shared main-menu logic (menu_init/menu_step/menu_item_key/
// menu_ch_done/choice_*/show_intro_page). Tier 3: its one
// std::sync::Mutex is a defensive guard in the single-threaded core — the
// no_std build uses menu_sync_shim::Mutex (same lock()/unwrap() surface).
#[path = "../modules/menu.rs"]
pub mod menu;

// Remaining Tier 2 game menus — engine_cc externs them for the menu states
// (briefing_*/info_*/password_*/show_hi_score_*/inventory).  Mechanical
// core:: swaps + alloc imports + cfg-gated DBG_* env hooks already applied.
#[path = "../modules/game_menu_briefing.rs"]
pub mod game_menu_briefing;
#[path = "../modules/game_menu_info.rs"]
pub mod game_menu_info;
#[path = "../modules/game_menu_inventory.rs"]
pub mod game_menu_inventory;
#[path = "../modules/game_menu_password.rs"]
pub mod game_menu_password;
#[path = "../modules/game_menu_show_hi_score.rs"]
pub mod game_menu_show_hi_score;

// sound_no_std — silent sound seam: engine_cc externs the sound helpers
// (pust/pust2/soundplaying/sound_enabled/reload_sound/pust_extra/Initsbx/
// LoadSounds); the Korvo-1 has no audio backend yet, so they are no-ops.
// (sound.rs itself stays Tier 3 — I2S backend is a later phase.)
#[path = "sound_no_std.rs"]
pub mod sound_no_std;

// menu_sync_shim — the no_std Mutex replacement menu.rs uses (single-threaded
// core: UnsafeCell + AtomicBool guard, same lock()/unwrap()/Deref surface).
pub mod menu_sync_shim {
    use core::cell::UnsafeCell;
    use core::sync::atomic::{AtomicBool, Ordering};

    #[derive(Debug)]
    pub struct LockError;

    pub struct Mutex<T> {
        cell: UnsafeCell<T>,
        locked: AtomicBool,
    }

    // Single-threaded engine core: the guard is defensive only, so a Sync impl
    // is sound here (the single-threaded core's Mutex is a
    // defensive guard).
    unsafe impl<T> Sync for Mutex<T> {}

    pub struct MutexGuard<'a, T> {
        m: &'a Mutex<T>,
    }

    impl<T> Mutex<T> {
        pub const fn new(v: T) -> Self {
            Self {
                cell: UnsafeCell::new(v),
                locked: AtomicBool::new(false),
            }
        }
        pub fn lock(&self) -> Result<MutexGuard<'_, T>, LockError> {
            if self.locked.swap(true, Ordering::Relaxed) {
                Err(LockError)
            } else {
                Ok(MutexGuard { m: self })
            }
        }
    }

    impl<T> Drop for MutexGuard<'_, T> {
        fn drop(&mut self) {
            self.m.locked.store(false, Ordering::Relaxed);
        }
    }

    impl<T> core::ops::Deref for MutexGuard<'_, T> {
        type Target = T;
        fn deref(&self) -> &T {
            unsafe { &*self.m.cell.get() }
        }
    }

    impl<T> core::ops::DerefMut for MutexGuard<'_, T> {
        fn deref_mut(&mut self) -> &mut T {
            unsafe { &mut *self.m.cell.get() }
        }
    }
}

// ---- sound::TConfig replica (the real sound module is a later phase) ------

/// Replica of the flat engine config record that `load235.rs` imports from
/// `sound` (`use crate::modules::sound::TConfig`; `g_cfg: TConfig` is the
/// CONFIG record). Verbatim copy of sound.rs's `pub struct TConfig` + its
/// zeroed `Default` impl. Layout must match C `t_config` (sizeof == 1352).
pub mod sound {
    use core::ffi::c_int;

    #[repr(C)]
    #[derive(Clone)]
    pub struct TConfig {
        pub zvuk: c_int,
        pub cfg_present: c_int,
        pub snd_credit: [u8; 12],
        pub snd_zober: [u8; 12],
        pub zvukovy_subor: [u8; 16],
        pub anim_file: [u8; 16],
        pub snd_port: [u8; 12],
        pub start_miestnost: [u8; 24],
        pub textura: [u8; 16],
        pub veci: [u8; 16],
        pub anim_def: [u8; 16],
        pub snd_objav: [u8; 12],
        pub snd_start: [u8; 12],
        pub snd_strata: [u8; 12],
        pub snd_koniec: [u8; 12],
        pub snd_succes: [u8; 12],
        pub snd_acces: [u8; 12],
        pub snd_zmizni: [u8; 12],
        pub snd_intro: [u8; 12],
        pub intro_obr: [u8; 16],
        pub snd_appear: [u8; 12],
        pub snd_theend: [u8; 12],
        pub outro_obr: [u8; 16],
        pub snd_score: [u8; 12],
        pub snd_zivot: [u8; 12],
        pub snd_maze: [u8; 12],
        pub flik_start: [u8; 32],
        pub flik_end: [u8; 32],
        pub msg: [[u8; 81]; 6],
        pub timer: u16,
        pub fli_abile: c_int,
        pub ja_set: c_int,
        pub scroll_sub: [u8; 16],
        pub vec_opt: [u8; 16],
        pub text_opt: [u8; 16],
        pub floor_opt: [u8; 16],
        pub test: c_int,
        pub mapx: [u8; 16],
        pub firstmap: [u8; 16],
        pub crc_checking: c_int,
        pub inicializacna_pauza: u16,
        pub snd_fireball: [u8; 12],
        pub snd_fir: [u8; 12],
        pub use_joystick: c_int,
        pub font: [u8; 16],
        pub snd_change: [u8; 12],
        pub scan_x1: u8,
        pub scan_x2: u8,
        pub scan_y1: u8,
        pub scan_y2: u8,
        pub gravity: u16,
        pub smart_jump: c_int,
        pub zvuky: [[u8; 16]; 17],
        pub start_stage: u8,
        pub freez_time: u8,
        pub unfreez_sound: u8,
        pub god_time: u8,
        pub ungod_sound: u8,
        pub start_action: u8,
    }

    // `TConfig` is all integer/byte arrays with no invalid-zero bit patterns,
    // so a zeroed value is valid and matches the C global's zero-init.
    impl Default for TConfig {
        fn default() -> Self {
            unsafe { core::mem::zeroed() }
        }
    }
}
