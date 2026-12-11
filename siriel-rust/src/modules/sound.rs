//! sound — port of `siriel-c/src/c/sound.c`.
//!
//! This is the FIRST module ported in the wrap-unsafe → refine-Rust experiment
//! The 12 exported functions keep the EXACT C ABI so the
//! rest of the C engine links against them unchanged. When `rust = ["sound"]`,
//! `csrc/sound.c` is dropped from the ref lib and these Rust exports satisfy the
//! callers — a transparent link-time replacement.
//!
//! FAITHFULNESS CONTRACT
//!   * The C `sound.c` is the reference. This port must produce the SAME
//!     observable behavior: same `[DBG-SND]` logs, same `sound_enabled()` /
//!     `soundplaying()` / `g_num_sounds`, and (when a backend is compiled in)
//!     the same mixed audio. In the *silent* backend (the default here) sound
//!     has NO frame effect, so we validate via the log + state oracle, not
//! frames.
//!
//! STATE
//!   * All of sound's own state (`g_samp[] g_n[] g_name[] g_ch[] g_sound_on
//!     g_num_sounds`) is `static` in sound.c — a Rust port OWNS it here.
//!   * The only things read from the C engine are `g_cfg` and `g_level_dat`. The DAT block reader
//!     `dat_load_array` is still C (datx not ported yet) and is called through
//!     an `unsafe extern` bridge — that bridge is peeled away when datx is
//!     ported.
//!
//! BACKENDS
//!   * Silent (this file): no device, no streaming. `pust` is a fire-and-forget
//!     no-op that still honours the debug WAV dump (SIRIEL_SOUND_DUMP) and the
//!     `[DBG-SND]` log.
//!   * ALSA / Raylib: add later by implementing the channel pump/mix behind the
//!     same 12 symbols. The channel table (`g_ch`) is already here.

// This whole module is only wired in when `sound` is the Rust port. When it is
// still C (`rust_sound` off) the exports/helpers below are intentionally
// unused — silence those lints in that build only, and keep dead-code checking
// live in the full-RUST parity build.
#![cfg_attr(not(rust_sound), allow(dead_code, unused_imports, unused_variables))]

use std::os::raw::{c_char, c_int};
// `c_uint` / `c_void` appear only in the Raylib audio surface (the AudioStream
// layout, the extern decls and the callback).  Import them only when that
// surface is compiled, so the silent (non-raylib) build stays warning-free.
#[cfg(all(target_os = "macos", feature = "raylib"))]
use std::os::raw::{c_uint, c_void};
use std::path::PathBuf;
use std::ptr;

// ---------------------------------------------------------------------------
// Constants (mirror sound.c)
// ---------------------------------------------------------------------------
const MAX_SOUNDS: usize = 20;
const DEFAULT_NUM_SOUNDS: usize = 16;
const SND_RATE: u32 = 11025; /* SMIX native DAT rate    */
const RAW_CAP: usize = 512 * 1024; /* max raw block read       */
const NCH: usize = 4; /* mixed channels           */
const MUSIC_SLOT: c_int = 5; /* protected music channel  */

// ---------------------------------------------------------------------------
// C globals / bridge functions we read (unsafe FFI)
// ---------------------------------------------------------------------------
extern "C" {
    static g_cfg: TConfig; /* flat engine config        */
    static g_level_dat: *const c_char; /* level DAT, or NULL        */
    // datx DAT reader — still C until datx is ported. Returns bytes loaded (>0)
    // or 0 on failure. Zero-fills `bufsz` bytes first (mirrors the C helper).
    fn dat_load_array(sub: *const c_char, kluc: *const c_char, buf: *mut u8, bufsz: c_int)
        -> c_int;
}

// ---------------------------------------------------------------------------
// Raylib / miniaudio audio surface (macOS only).
//
// These mirror the `HAS_RAYLIB_AUDIO` path in `siriel-c/src/c/sound.c`.  The
// `AudioStream` layout is copied from raylib.h:
//     typedef struct AudioStream {
//         rAudioBuffer  *buffer, *processor;  // 2 pointers
//         unsigned int   sampleRate, sampleSize, channels;  // 3 × uint
//     } AudioStream;
// It is `Copy` (28 bytes of POD + pointers) so it can cross the FFI by value
// exactly like the C `AudioStream` argument.  Gated to macOS: the audio
// frameworks (AudioToolbox/AudioUnit/CoreAudio) only exist there, and the
// backend is only *enabled* on macOS anyway (see raylib_backend_enabled).
// ---------------------------------------------------------------------------
#[cfg(all(target_os = "macos", feature = "raylib"))]
#[repr(C)]
#[derive(Copy, Clone)]
#[allow(non_snake_case)] // mirror raylib.h field names exactly
struct AudioStream {
    buffer: *const c_void,
    processor: *const c_void,
    sampleRate: c_uint,
    sampleSize: c_uint,
    channels: c_uint,
}

#[cfg(all(target_os = "macos", feature = "raylib"))]
extern "C" {
    fn InitAudioDevice() -> ();
    fn IsAudioDeviceReady() -> bool;
    fn LoadAudioStream(sampleRate: c_uint, sampleSize: c_uint, channels: c_uint) -> AudioStream;
    fn IsAudioStreamValid(stream: AudioStream) -> bool;
    fn SetAudioStreamBufferSizeDefault(buf_size: c_uint);
    fn PlayAudioStream(stream: AudioStream);
    // Raylib pulls frames through THIS callback (called from raylib's own
    // audio thread) whenever its buffer needs refill — so we never overfill
    // and never segfault.  This mirrors sound.c's `audio_stream_cb`.
    fn SetAudioStreamCallback(stream: AudioStream, callback: extern "C" fn(*mut c_void, c_uint));
}

// The opaque handle is handed to raylib and driven by raylib's own audio
// thread (via our SetAudioStreamCallback).  It carries no Rust-managed data, so
// it is safe to ship across threads even though it holds raw pointers.
#[cfg(all(target_os = "macos", feature = "raylib"))]
unsafe impl Send for AudioStream {}

// ---------------------------------------------------------------------------
// Rust replica of the C `t_config` (see siriel.h). Layout verified against C:
// sizeof == 1352, offsets match `offsetof`. If this drifts, sound reads garbage.
// ---------------------------------------------------------------------------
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

// `#[derive(Default)]` is unavailable for the `[u8; 81]` / `[u8; 256]` fields
// on this toolchain (arrays > 32 predate const-generic `Default`), so build it
// by hand.  `TConfig` is all integer/byte arrays with no invalid-zero bit
// patterns (no bool/char/reference), so a zeroed value is valid and matches the
// C global's zero-initialisation.
impl Default for TConfig {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

fn read_cfg() -> TConfig {
    // Copy the 1352-byte struct out of the C global.
    unsafe { ptr::addr_of!(g_cfg).read() }
}

// ---------------------------------------------------------------------------
// Owned state (mirrors the `static`s in sound.c)
// ---------------------------------------------------------------------------
// The `snd` / `rem` / `name` / `logged_done` fields are only read by the
// channel mixer (`mix_into`) and `ch_play`, both of which live behind the
// Raylib backend.  In the silent (non-raylib) build those are the only readers,
// so allow the fields to be dead there (the C backend always maintained them,
// but nothing consumed the channels without a device).
#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "raylib"), allow(dead_code))]
struct Chan {
    active: bool,
    /* Index into g_samp[] of the block still to play (== MAX_SOUNDS when
     * none).  The mixer reads g_samp[ch.snd] under the lock each period, so we
     * never hold a raw pointer into a Vec that could be reallocated by a
     * reload — the C backend stores a *const i16 into g_samp[snd], but that
     * pointer is only valid while the Vec lives, which is awkward in Rust. */
    snd: usize,
    rem: usize,
    name: [u8; 16],
    logged_done: bool,
}

impl Chan {
    const fn inactive() -> Self {
        Chan {
            active: false,
            snd: MAX_SOUNDS,
            rem: 0,
            name: [0; 16],
            logged_done: false,
        }
    }
}

struct State {
    // Heap-allocated (was `[u8; RAW_CAP]` = 512 KiB on the stack). On wasm32 the
    // stack starts at only 1 MiB (`$__stack_pointer`), so a 512 KiB stack
    // allocation in `State::default()` overflowed it and trapped with
    // "memory access out of bounds". Kept as a field only for source parity
    // with sound.c; it is never read (see decode_block, which uses its own
    // heap buffer).
    #[allow(dead_code)]
    g_raw: Box<[u8]>,
    g_samp: [Option<Vec<i16>>; MAX_SOUNDS],
    g_n: [usize; MAX_SOUNDS],
    g_name: [[u8; 16]; MAX_SOUNDS],
    g_ch: [Chan; NCH],
    g_sound_on: bool,
    g_num_sounds: usize,
    g_dump_dir: Option<PathBuf>,
    // Raylib audio backend (macOS only).  Mirrors sound.c's `g_stream` /
    // `g_stream_ready`.  raylib's audio thread streams this handle via the
    // registered callback.
    #[cfg(all(target_os = "macos", feature = "raylib"))]
    g_stream: AudioStream,
    #[cfg(all(target_os = "macos", feature = "raylib"))]
    g_stream_ready: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            g_raw: vec![0u8; RAW_CAP].into_boxed_slice(),
            g_samp: std::array::from_fn(|_i| -> Option<Vec<i16>> { None }),
            g_n: [0; MAX_SOUNDS],
            g_name: [[0u8; 16]; MAX_SOUNDS],
            g_ch: [Chan::inactive(); NCH],
            g_sound_on: false,
            g_num_sounds: DEFAULT_NUM_SOUNDS,
            g_dump_dir: None,
            // Raylib stream handle + ready flag (macOS only).  cfg-gating the
            // individual fields (not a block) keeps the struct literal valid
            // on both platforms.
            #[cfg(all(target_os = "macos", feature = "raylib"))]
            g_stream: AudioStream {
                buffer: ptr::null(),
                processor: ptr::null(),
                sampleRate: 0,
                sampleSize: 0,
                channels: 0,
            },
            #[cfg(all(target_os = "macos", feature = "raylib"))]
            g_stream_ready: false,
        }
    }
}

// One global, locked per call. Silent backend is single-threaded, so there is
// no contention / deadlock risk (mirrors sound.c's `static` + g_snd_mutex).
static S: std::sync::OnceLock<std::sync::Mutex<State>> = std::sync::OnceLock::new();

fn state() -> &'static std::sync::Mutex<State> {
    S.get_or_init(|| std::sync::Mutex::new(State::default()))
}

// ---------------------------------------------------------------------------
// Small helpers (mirror the static helpers in sound.c)
// ---------------------------------------------------------------------------

// dekoduj2(1,b): Caesar +2 used by the DAT. byte 0 stays 0.
fn dekoduj2(b: u8) -> u8 {
    b.wrapping_add(2)
}

// Read a NUL-terminated C string from a fixed [u8; N] field (stops at NUL).
fn cstr_from_arr<const N: usize>(a: &[u8; N]) -> String {
    let mut n = 0;
    while n < a.len() && a[n] != 0 {
        n += 1;
    }
    String::from_utf8_lossy(&a[..n]).to_string()
}

// Read a NUL-terminated C string from a raw pointer.
fn cstr_from_ptr(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    unsafe {
        while !p.add(n).is_null() {
            if *p.add(n) == 0 {
                break;
            }
            n += 1;
        }
        let bytes = ptr::slice_from_raw_parts(p as *const u8, n);
        String::from_utf8_lossy(&*bytes).to_string()
    }
}

// strncpy(dst, src, 15): copy up to 15 bytes and NULL-PAD the remainder,
// exactly like C's strncpy(dst, src, 15).  The null-pad matters: a shorter
// name overwriting a longer one (e.g. "ZNAEC" over "NOSOUND" in slot 5) must
// clear the trailing bytes, else stale tail ("ND") leaks into the [DBG-SND]
// log and breaks name-based lookups in pust_by_name / reload_sound.
fn strncpy15(dst: &mut [u8; 16], src: &str) {
    let b = src.as_bytes();
    let n = b.len().min(15);
    dst[..n].copy_from_slice(&b[..n]);
    for i in n..15 {
        dst[i] = 0;
    }
    // dst[15] intentionally left as-is (C strncpy(dst,src,15) writes only 15
    // bytes; byte 15 is out of range).
}

// Default DAT: g_level_dat if present, else "MAIN.DAT".
fn default_dat(_s: &State) -> String {
    let gld = unsafe { g_level_dat };
    if gld.is_null() {
        "MAIN.DAT".to_string()
    } else {
        let z = cstr_from_ptr(gld);
        if z.is_empty() {
            "MAIN.DAT".to_string()
        } else {
            z
        }
    }
}

// decode_block(dat, name): load the block, decrypt (Caesar +2), convert signed
// 8-bit -> signed 16-bit (<< 8). Mirrors sound.c decode_block exactly.
// Returns (decoded PCM, byte count).
fn decode_block(dat: &str, name: &str) -> (Option<Vec<i16>>, usize) {
    if dat.is_empty() || name.is_empty() {
        return (None, 0);
    }
    // Heap buffer (was `[0u8; RAW_CAP]` = 512 KiB on the stack). wasm32's 1 MiB
    // stack cannot hold this; a Vec keeps it on the heap. Mirrors sound.c's
    // `static unsigned char g_raw[512*1024]` (global, not stack).
    let mut raw: Vec<u8> = vec![0u8; RAW_CAP];
    let n = unsafe {
        dat_load_array(
            dat.as_ptr() as *const c_char,
            name.as_ptr() as *const c_char,
            raw.as_mut_ptr(),
            RAW_CAP as c_int,
        )
    };
    let n = n.max(0) as usize;
    if n == 0 {
        return (None, 0);
    }
    let mut pcm = Vec::with_capacity(n);
    for i in 0..n {
        let d = dekoduj2(raw[i]);
        let sb = d as i8; // signed 8-bit
        pcm.push((sb as i16) << 8);
    }
    (Some(pcm), n)
}

// Read a 12-byte config field as an owned string (empty if first byte is 0).
fn cfg_field(f: &[u8; 12]) -> String {
    if f[0] != 0 {
        cstr_from_arr(f)
    } else {
        String::new()
    }
}

// build_sound_table(): mirror SI35.PAS sound table (0-based).
fn build_sound_table(s: &mut State) {
    let cfg = read_cfg();
    strncpy15(&mut s.g_name[0], &cfg_field(&cfg.snd_credit));
    strncpy15(&mut s.g_name[1], &cfg_field(&cfg.snd_zober));
    strncpy15(&mut s.g_name[2], &cfg_field(&cfg.snd_port));
    strncpy15(&mut s.g_name[3], "NOSOUND");
    strncpy15(&mut s.g_name[4], &cfg_field(&cfg.snd_fireball));
    strncpy15(&mut s.g_name[5], "NOSOUND");
    strncpy15(&mut s.g_name[6], &cfg_field(&cfg.snd_fir));
    strncpy15(&mut s.g_name[7], &cfg_field(&cfg.snd_change));

    // Level SNDX replacement sounds (indices 8..).
    let max_idx = 17; // sizeof(g_cfg.zvuky)/sizeof(g_cfg.zvuky[0])
    let mut m = 0;
    while m + 8 < max_idx {
        let field = &cfg.zvuky[m + 8];
        if field[0] != 0 {
            strncpy15(&mut s.g_name[m + 8], &cstr_from_arr(field));
        } else {
            s.g_name[m + 8][0] = 0;
        }
        m += 1;
    }
    while m < MAX_SOUNDS {
        s.g_name[m][0] = 0;
        m += 1;
    }
}

// Compact faithful WAV dump (debug: SIRIEL_SOUND_DUMP). Mirrors write_wav.
fn dump_wav(dir: &PathBuf, idx: usize, pcm: &[i16], name: [u8; 16], rate: u32) {
    if pcm.is_empty() {
        return;
    }
    let label = cstr_from_arr(&name);
    let path = dir.join(format!("snd_{:02}_{}.wav", idx, label));
    if let Ok(f) = std::fs::File::create(&path) {
        use std::io::Write;
        let mut w = std::io::BufWriter::new(f);
        // 44-byte RIFF/WAVE header, matching C write_wav exactly. The size
        // fields are 32-bit LE (u32), NOT u64 -- a u64.to_le_bytes() is 8
        // bytes and would corrupt the layout.
        let data_size_u64 = pcm.len() as u64 * 2;
        let mut hdr: Vec<u8> = Vec::with_capacity(44);
        hdr.extend_from_slice(b"RIFF");
        hdr.extend_from_slice(&((36 + data_size_u64) as u32).to_le_bytes());
        hdr.extend_from_slice(b"WAVE");
        hdr.extend_from_slice(b"fmt ");
        hdr.extend_from_slice(&16u32.to_le_bytes());
        hdr.extend_from_slice(&1u16.to_le_bytes());
        hdr.extend_from_slice(&1u16.to_le_bytes());
        hdr.extend_from_slice(&rate.to_le_bytes());
        hdr.extend_from_slice(&((rate * 2).to_le_bytes()));
        hdr.extend_from_slice(&2u16.to_le_bytes());
        hdr.extend_from_slice(&16u16.to_le_bytes());
        hdr.extend_from_slice(b"data");
        hdr.extend_from_slice(&(data_size_u64 as u32).to_le_bytes());
        let _ = w.write_all(&hdr);
        let mut raw = vec![0u8; pcm.len() * 2];
        for (i, s) in pcm.iter().enumerate() {
            raw[i * 2..i * 2 + 2].copy_from_slice(&s.to_le_bytes());
        }
        let _ = w.write_all(&raw);
    }
}

// ---------------------------------------------------------------------------
// Raylib / miniaudio audio backend (macOS only) — mirrors
// siriel-c/src/c/sound.c `HAS_RAYLIB_AUDIO`.
//
// We hand the mix to raylib's OWN callback thread (`sireli_audio_stream_cb`),
// exactly like the C `audio_stream_cb`.  Raylib calls the callback whenever its
// buffer needs refill, so it controls the pace and we can never overfill /
// segfault (a self-pushing `UpdateAudioStream` thread could not guarantee that
// — it pushed ~90× the drain rate and crashed).  Each call mixes every active
// channel into the supplied buffer (see mix_into below); several sounds -- the
// protected background music plus any SFX -- are summed and each drains to its
// own end.
//
// The channel table (g_ch) is written by pust() on the game thread and read by
// the callback, so mix_into takes the global lock, exactly like the C
// mix_channels.
// ---------------------------------------------------------------------------

// Is the Raylib backend actually in use?  On macOS the Raylib / Core Audio
// backend is the DEFAULT (this is what the working C engine did on Darwin, so
// sound works out of the box).  Set SIRIEL_SOUND_BACKEND=silent to mute it —
// handy for headless parity runs where you want audio off.  On non-mac hosts
// the backend never links, so we stay silent regardless of the env var.
#[cfg(all(target_os = "macos", feature = "raylib"))]
fn raylib_backend_enabled() -> bool {
    !std::env::var("SIRIEL_SOUND_BACKEND")
        .ok()
        .map(|v| v.eq_ignore_ascii_case("silent"))
        .unwrap_or(false)
}

#[cfg(not(target_os = "macos"))]
#[cfg_attr(not(feature = "raylib"), allow(dead_code))] // only call site is macOS-gated
fn raylib_backend_enabled() -> bool {
    // Raylib audio only links on macOS (needs the Core Audio frameworks).
    false
}

// Saturation-mix: sum the channel's PCM into <out> (pre-silenced by the caller)
// and clamp, so several sounds summed never clip.  Advances the channel cursor.
// Mirrors sound.c mix_channels exactly.  <s> must be locked.
#[cfg(all(target_os = "macos", feature = "raylib"))]
fn mix_into(s: &mut State, out: &mut [i16], frames: usize) {
    for c in 0..NCH {
        // Snapshot the channel (immutable borrow ends before we mutate it).
        let active = s.g_ch[c].active;
        let mut rem = s.g_ch[c].rem;
        let snd = s.g_ch[c].snd;
        let name = s.g_ch[c].name;
        let logged_done = s.g_ch[c].logged_done;
        if !active || rem == 0 {
            continue;
        }

        // How many of the channel's remaining frames can we take this period?
        let n = frames.min(rem);
        if let Some(samp) = s.g_samp[snd].as_deref() {
            let avail = samp.len();
            // Cursor into the vec = avail - rem (the already-played prefix).
            let start = avail - rem.min(avail);
            let n = n.min(avail - start);
            for i in 0..n {
                let acc = out[i] as i32 + samp[start + i] as i32;
                if acc > 32767 {
                    out[i] = 32767;
                } else if acc < -32768 {
                    out[i] = -32768;
                } else {
                    out[i] = acc as i16;
                }
            }
        }

        rem -= n;
        if rem == 0 {
            // Channel drained: free the slot and log once (like the C path).
            if !logged_done && std::env::var("DBG_SOUND").is_ok() {
                let label = if name[0] != 0 {
                    cstr_from_arr(&name)
                } else {
                    "(empty)".to_string()
                };
                eprintln!("[DBG-SND] -> '{}' done", label);
            }
            s.g_ch[c].active = false;
            s.g_ch[c].logged_done = false;
        }
        s.g_ch[c].rem = rem;
    }
}

// Point a channel at a fresh sound.  Music (slot MUSIC_SLOT) always uses the
// protected channel 0 (never preempted by SFX); an SFX takes the first free
// SFX channel, preempting the busiest one if all are busy.  Mirrors sound.c
// ch_play.  <s> must be locked.
#[cfg(all(target_os = "macos", feature = "raylib"))]
fn ch_play(s: &mut State, snd: usize, n: usize, name: &str) {
    let mut idx = 0usize; // protected music channel
    if snd != MUSIC_SLOT as usize {
        let mut free: Option<usize> = None;
        let mut busy: Option<usize> = None;
        for c in 1..NCH {
            if !s.g_ch[c].active {
                free = Some(c);
                break;
            }
            match busy {
                Some(b) if s.g_ch[b].rem >= s.g_ch[c].rem => {}
                _ => busy = Some(c),
            }
        }
        idx = free.unwrap_or_else(|| busy.unwrap()); // first free, else busiest
    }

    let ch = &mut s.g_ch[idx];
    ch.active = true;
    ch.snd = snd;
    ch.rem = n;
    ch.name = [0u8; 16];
    let b = name.as_bytes();
    let k = b.len().min(15);
    ch.name[..k].copy_from_slice(&b[..k]);
    ch.logged_done = false;
}

// Initialise the shared raylib audio device + stream once.  Registers our
// callback (raylib pulls frames through it) and returns the stream on success
// (matching sound.c snd_raylib_init returning 1).
#[cfg(all(target_os = "macos", feature = "raylib"))]
fn snd_raylib_init() -> Option<AudioStream> {
    static AUDIO_INIT: std::sync::Once = std::sync::Once::new();
    AUDIO_INIT.call_once(|| unsafe {
        InitAudioDevice();
    });
    if unsafe { IsAudioDeviceReady() } == false {
        return None;
    }
    let stream = unsafe { LoadAudioStream(SND_RATE, 16, 1) };
    if unsafe { IsAudioStreamValid(stream) } == false {
        return None;
    }
    unsafe {
        SetAudioStreamBufferSizeDefault(1024);
    }
    // Hand the mix to raylib's audio thread via our callback (mirrors
    // sound.c: SetAudioStreamCallback(g_stream, audio_stream_cb)).
    unsafe {
        SetAudioStreamCallback(stream, sireli_audio_stream_cb);
    }
    unsafe {
        PlayAudioStream(stream);
    }
    Some(stream)
}

// Raylib audio callback (called from raylib's own audio thread whenever its
// buffer needs refill).  Mirrors sound.c audio_stream_cb exactly: silence the
// supplied buffer, then mix every active channel into it.  <buffer> holds
// <frames> mono i16 samples.  We take the global lock so the read is consistent
// with ch_play() on the game thread — exactly like the C mix_channels.
//
// The lock uses unwrap_or_else(|e| e.into_inner()) (not unwrap) so a panic on
// the game thread does not poison the lock and cascade into the audio thread.
#[cfg(all(target_os = "macos", feature = "raylib"))]
#[no_mangle]
extern "C" fn sireli_audio_stream_cb(buffer: *mut c_void, frames: c_uint) {
    let n = frames as usize;
    let out = unsafe { std::slice::from_raw_parts_mut(buffer as *mut i16, n) };
    for b in out.iter_mut() {
        *b = 0; // base silence, like sound.c's memset
    }
    let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
    mix_into(&mut s, out, n);
}

// ---------------------------------------------------------------------------
// Exported surface (sound.h) — same ABI as the C engine expects.
// ---------------------------------------------------------------------------

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn Initsbx() {
    let mut s = state().lock().unwrap();
    let cfg = read_cfg();
    s.g_sound_on = if cfg.cfg_present != 0 {
        cfg.zvuk != 0
    } else {
        true
    };
    if !s.g_sound_on {
        return;
    }
    /* silent backend: no device. Honour the debug-dump env like the C code. */
    s.g_dump_dir = std::env::var("SIRIEL_SOUND_DUMP")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);

    /* Raylib audio backend (macOS only).  When enabled we init the device +
     * stream once and register our callback (raylib pulls frames on its own
     * audio thread — no Rust pump thread).  On other hosts
     * raylib_backend_enabled() is false, so we stay silent (no link error).
     * Dump mode takes precedence (no playback, only WAV files). */
    #[cfg(all(target_os = "macos", feature = "raylib"))]
    {
        if s.g_dump_dir.is_none() && raylib_backend_enabled() {
            match snd_raylib_init() {
                Some(stream) => {
                    s.g_stream = stream;
                    s.g_stream_ready = true;
                    eprintln!("[DBG-SND] raylib audio backend initialised");
                }
                None => {
                    eprintln!("[DBG-SND] raylib audio device unavailable -> silent");
                }
            }
        }
    }
}

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn LoadSounds() {
    let cfg = read_cfg();
    if std::env::var("DBG_SOUND").is_ok() {
        let gld = unsafe { g_level_dat };
        let gld_s = if gld.is_null() {
            "(null)".to_string()
        } else {
            cstr_from_ptr(gld)
        };
        eprintln!(
            "[DBG-SND] LoadSounds: cfg_present={} zvuk={} snd_zober='{}' zvukovy_subor='{}' g_level_dat='{}'",
            cfg.cfg_present,
            cfg.zvuk,
            cstr_from_arr(&cfg.snd_zober),
            cstr_from_arr(&cfg.zvukovy_subor),
            gld_s,
        );
    }

    let mut s = state().lock().unwrap();
    s.g_sound_on = if cfg.cfg_present != 0 {
        cfg.zvuk != 0
    } else {
        true
    };
    if !s.g_sound_on {
        return;
    }
    let zov = cstr_from_arr(&cfg.zvukovy_subor);
    let dat: String = if !zov.is_empty() {
        zov
    } else {
        default_dat(&s)
    };
    build_sound_table(&mut s);
    for k in 0..s.g_num_sounds.min(MAX_SOUNDS) {
        let name = if s.g_name[k][0] != 0 {
            cstr_from_arr(&s.g_name[k])
        } else {
            "NOSOUND".to_string()
        };
        let (samp, n) = decode_block(&dat, &name);
        s.g_samp[k] = samp;
        s.g_n[k] = n;
    }

    if std::env::var("DBG_SOUND").is_ok() {
        eprintln!("[SOUND] loaded {} blocks from '{}'", s.g_num_sounds, dat);
        for k in 0..s.g_num_sounds.min(MAX_SOUNDS) {
            let label = if s.g_name[k][0] != 0 {
                cstr_from_arr(&s.g_name[k])
            } else {
                "(empty)".to_string()
            };
            eprintln!(
                "[SOUND]   [{}] {:<10} {} samples ({:.2}s)",
                k,
                label,
                s.g_n[k],
                s.g_n[k] as f64 / SND_RATE as f64
            );
        }
    }
}

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn stop_all_sounds() {
    let mut s = state().lock().unwrap();
    /* Only the SFX channels: protect the music channel, like the C code. */
    for c in 1..NCH {
        s.g_ch[c] = Chan::inactive();
    }
}

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn pust(snd: c_int) {
    // The channel pump (`ch_play(&mut s, …)`) only exists behind the Raylib
    // backend, so `s` is mutable only in that build. Declare it mut conditionally
    // to stay warning-free in the silent (non-raylib) build too.
    #[cfg(all(target_os = "macos", feature = "raylib"))]
    let mut s = state().lock().unwrap();
    #[cfg(not(all(target_os = "macos", feature = "raylib")))]
    let s = state().lock().unwrap();
    if snd < 0 || snd as usize >= s.g_num_sounds || snd as usize >= MAX_SOUNDS {
        return;
    }
    let snd = snd as usize;

    /* Debug dump mode: write the decoded sound to a WAV and return. */
    if let Some(ref dir) = s.g_dump_dir {
        if let Some(ref pcm) = s.g_samp[snd] {
            dump_wav(dir, snd, pcm, s.g_name[snd], SND_RATE);
        }
        return;
    }

    /* Raylib backend (macOS): queue the sound on a channel; raylib's audio
     * callback then streams it.  Mirrors sound.c: skip if the stream is not
     * ready, the block is empty, or there are 0 samples.  ch_play points the
     * (first-free / busiest-preempted) channel at g_samp[snd] and the callback
     * drains it — non-blocking, so background music + SFX overlap. */
    #[cfg(all(target_os = "macos", feature = "raylib"))]
    {
        if s.g_stream_ready {
            let n = s.g_n[snd];
            if s.g_samp[snd].is_some() && n > 0 {
                let name = if s.g_name[snd][0] != 0 {
                    cstr_from_arr(&s.g_name[snd])
                } else {
                    String::new()
                };
                ch_play(&mut s, snd, n, &name);
            }
        }
    }

    /* Debug log.  Matches the C format exactly, including the duration. */
    if std::env::var("DBG_SOUND").is_ok() {
        let name = if s.g_name[snd][0] != 0 {
            cstr_from_arr(&s.g_name[snd])
        } else {
            "(empty)".to_string()
        };
        eprintln!(
            "[DBG-SND] play idx={} '{}' {} samples ({:.2}s)",
            snd,
            name,
            s.g_n[snd],
            s.g_n[snd] as f64 / SND_RATE as f64,
        );
    }
}

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn soundplaying(_num: c_int) -> c_int {
    /* Silent backend: nothing is ever draining. (With a backend this checks
     * the SFX channels 1..NCH, mirroring sound.c.) */
    let s = state().lock().unwrap();
    let mut p = 0;
    for c in 1..NCH {
        if s.g_ch[c].active {
            p = 1;
            break;
        }
    }
    p
}

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn pust_by_name(name: *const c_char) {
    if name.is_null() {
        return;
    }
    let name = cstr_from_ptr(name);
    let s = state().lock().unwrap();
    for k in 0..s.g_num_sounds.min(MAX_SOUNDS) {
        if s.g_name[k][0] != 0 && cstr_from_arr(&s.g_name[k]) == name {
            drop(s); // release lock before the nested pust() re-locks
            pust(k as c_int);
            return;
        }
    }
}

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn pust2(snd: c_int) {
    pust(snd);
}

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn pust_extra(n: c_int) {
    pust(n);
}

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn reload_sound(num: c_int, _datfile: *const c_char, meno_hlavy: *const c_char) {
    let mut s = state().lock().unwrap();
    if !s.g_sound_on {
        return;
    }
    if num < 0 || num as usize >= MAX_SOUNDS {
        return;
    }
    let num = num as usize;

    /* Stop SFX (and protected music if reloading the music slot), free old. */
    for c in 1..NCH {
        s.g_ch[c] = Chan::inactive();
    }
    if num == MUSIC_SLOT as usize {
        s.g_ch[0] = Chan::inactive();
    }
    s.g_samp[num] = None;
    s.g_n[num] = 0;

    /* Which DAT? NOSOUND -> MAIN.DAT, else the level's zvukovy_subor. */
    let dat: String = if !meno_hlavy.is_null() {
        let mh = cstr_from_ptr(meno_hlavy);
        if !mh.is_empty() && mh != "NOSOUND" {
            let zov = cstr_from_arr(&read_cfg().zvukovy_subor);
            if !zov.is_empty() {
                zov
            } else {
                default_dat(&s)
            }
        } else {
            "MAIN.DAT".to_string()
        }
    } else {
        default_dat(&s)
    };

    let name = if !meno_hlavy.is_null() {
        cstr_from_ptr(meno_hlavy)
    } else {
        String::new()
    };
    let (samp, n) = decode_block(&dat, &name);
    s.g_samp[num] = samp;
    s.g_n[num] = n;

    /* Keep the lookup label in sync with the block actually loaded. */
    if !name.is_empty() && name != "NOSOUND" {
        strncpy15(&mut s.g_name[num], &name);
    }
}

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn set_zvuk(on: c_int) {
    let mut s = state().lock().unwrap();
    s.g_sound_on = on != 0;
}

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn set_numsounds(n: c_int) {
    if n > 0 && n < MAX_SOUNDS as c_int {
        let mut s = state().lock().unwrap();
        s.g_num_sounds = n as usize;
    }
}

#[cfg(rust_sound)]
#[no_mangle]
pub extern "C" fn sound_enabled() -> c_int {
    let s = state().lock().unwrap();
    s.g_sound_on as c_int
}

// ---------------------------------------------------------------------------
// Self-test: verify the Rust t_config layout matches C (sizeof == 1352).
// Run with: cargo test --no-run, then ./target/debug/deps/siriel_rust-*
// ---------------------------------------------------------------------------
#[cfg(test)]
mod layout_test {
    use super::*;
    #[test]
    fn tconfig_sizeof_matches_c() {
        assert_eq!(
            std::mem::size_of::<TConfig>(),
            1352,
            "TConfig layout drifted from C t_config"
        );
    }
}
