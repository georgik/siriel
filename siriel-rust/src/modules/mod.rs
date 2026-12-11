//! modules/ — one file per C module.
//!
//! Each module is INERT by default: the C ref lib (built from csrc/) provides
//! its symbols, and the crate just links the proven C. To port a module:
//!
//!   1. Add its name to build/modules.toml  (`rust = ["sound"]`).
//!   2. build.rs then sets `#[cfg(rust_<mod>)]` for you.
//!   3. Implement the exports in src/modules/<mod>.rs (guarded by that cfg).
//!   4. `cargo build` — the C source for that module is dropped from the ref
//!      lib, so the Rust `#[no_mangle]` symbols are what the rest of the C
//!      engine links against.
//!
//! Adding more modules = create src/modules/<mod>.rs and add `pub mod <mod>;`
//! here.

pub mod datx;
pub mod engine_cc;
pub mod engine_globals;
pub mod flic;
pub mod game_menu_briefing;
pub mod game_menu_info;
pub mod game_menu_inventory;
pub mod game_menu_password;
pub mod game_menu_quit;
pub mod game_menu_select_level;
pub mod game_menu_show_hi_score;
pub mod load235;
pub mod menu;
pub mod siriel_core;
pub mod sound;
