/* =====================================================================
 * siriel_core.h  -  the clean, platform-agnostic C API for the Siriel
 *                  3.5 engine core (the "C-C" engine, src/c/engine.c).
 *
 * This is the SINGLE boundary the frontend talks to. It wraps the engine's
 * FPC-mangled exports (P$SIRIEL3_$$_ENGINE_*) so the front-end never has to
 * know about Pascal symbol mangling -- it just calls siriel_init(),
 * siriel_step(), siriel_press_key(), etc.
 *
 * Why the wrapper exists (and why the engine still exports FPC-mangled
 * symbols): the C-C engine is a DROP-IN replacement for the original
 * Pascal SI35.PAS engine. Keeping the exact FPC-mangled entry points under
 * __asm__ labels means host_engine.c (the proven headless FPC-host) links
 * UNCHANGED whether the engine half is Pascal or pure C. The wrapper here is
 * a thin, readable layer ON TOP of that contract -- it does NOT change it.
 *
 * Design note: the engine keeps its global state (g_cfg, st, g_vec, ...),
 * mirroring the Pascal original's unit-level globals. That mirroring is what
 * lets us verify the C port bit-for-bit, and it lets a maintainer read ALL of
 * the game state from one place (src/c/siriel.h). We do NOT force everything
 * into a single context struct -- that would break the symbol ABI and diverge
 * from the Pascal semantics the whole project is built on. See
 * wiki/modules/forward-path.md.
 *
 * The framebuffer the core exposes is 640x480x24 (R8G8B8), contiguous, exactly
 * what a renderer must display.
 * ===================================================================== */
#ifndef SIRIEL_CORE_H
#define SIRIEL_CORE_H

#include <stdint.h>

/* Screen geometry -- matches the expanded framebuffer the core writes. */
#define SIRIEL_FW   640
#define SIRIEL_FH   480
#define SIRIEL_FB_BYTES (SIRIEL_FW * SIRIEL_FH * 3)   /* 921600 */

/* --------------------------------------------------------------------- */
/* Lifecycle.                                                            */
/* --------------------------------------------------------------------- */

/* Initialise the engine: load the DAT palette, set up the run loop at boot
 * (state 0 = intro menu). Idempotent-ish: call once at startup. */
void siriel_init(void);

/* Tear the engine down. Called when the run is over (state==9) or on exit. */
void siriel_shutdown(void);

/* --------------------------------------------------------------------- */
/* Per-step calls (call exactly once per game tick).                     */
/* --------------------------------------------------------------------- */

/* Advance the engine by one step. Drives the run-loop state machine. */
void siriel_step(void);

/* Feed the virtual clock. C owns the clock: pass g_clock += 77 each step,
 * mirroring the 4608 Hz DOS tick at ~60 steps/s. The engine only reads it,
 * so the exact value does not affect game behaviour -- only timing. */
void siriel_set_clock(int clock);

/* Inject one DOS key word (scan<<8 | ascii) into the engine BEFORE the next
 * siriel_step(). Siriel's menu matcher (GAME.INC.choice_step) reads at most
 * one choice per step, so feed at most one key per step. Use the dos_key_word
 * helpers in the frontend to build the word from a Raylib KEY_*. */
void siriel_press_key(uint16_t dos_key);

/* --------------------------------------------------------------------- */
/* Reads.                                                                */
/* --------------------------------------------------------------------- */

/* Pointer to the 640x480x24 R8G8B8 framebuffer (FrameRGB). Valid after
 * siriel_step(). Do not free -- it is owned by the core. */
const unsigned char *siriel_framebuffer(void);

/* Current run-loop state (es_state): 0 boot, 10 intro menu, 11 menu tick,
 * 12 level selector, 30 objective, 21 gameplay, 22 level-complete, 9 done. */
int siriel_state(void);

/* Game generation counter (monotonic per level/respawn). Useful for change
 * detection and debugging; the frontend can ignore it. */
int siriel_generation(void);

#endif /* SIRIEL_CORE_H */
