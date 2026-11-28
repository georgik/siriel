/* =====================================================================
 * siriel_window.c  -  SINGLE-PROCESS front-end for the Siriel 3.5 C-C
 *                    engine (pure C + Raylib).
 *
 * This is the merged successor of the old two-process layout:
 *
 *     OLD:  cdrv_engine (host_engine.c + engine.c + fb_shm.c)
 *                |  POSIX shared-memory (framebuffer + key ring)
 *                v
 *           cdrv_window (host_window.c + Raylib)   +   cdrv_run (launch)
 *
 *     NEW:  cdrv  (siriel_window.c + siriel_core.c + engine.c)  -- ONE binary.
 *
 * The engine core (engine.c) still exports its FPC-mangled symbols; the
 * front-end talks to it through the clean C API in siriel_core.h instead of
 * via shared memory. There is no longer a second process, a launcher, or a
 * shared segment -- the front-end calls siriel_step() and reads
 * siriel_framebuffer() directly. This is what unlocks portable single-binary
 * builds (WASM / mobile / ESP32) -- see wiki/modules/forward-path.md.
 *
 * What is kept verbatim from the proven two-process code so behaviour is
 * identical:
 *   - the Raylib window setup and the "do not register our own GLFW callback"
 *     rule (poll Raylib's GetKeyPressed/GetCharPressed instead) -- see the
 *     long note in the old host_window.c header,
 *   - the DOS-key-word mapping (dos_key_word / dos_release_word /
 *     dos_word_for_char) that Siriel's JxGRAF menu matcher expects,
 *   - the engine-driving loop: C owns the clock (+77/step), feeds at most one
 *     key per step, then engine_step(); exit on state==9 or window close.
 *
 * The only thing that changed is the transport: the shm key ring became a
 * small in-process ring, and the framebuffer copy became a direct read.
 * ===================================================================== */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <signal.h>

#include "raylib.h"
#include "port.h"
#include "siriel_core.h"
#include "siriel.h"   /* g_num_disks -- the boot-time DAT scan result */

/* macOS window-visibility/focus helpers (activate_macos.m). Passing the
 * NSWindow* lets us promote the window to the KEY window so GLFW receives
 * keystrokes (the Terminal otherwise keeps the key slot). Only built/linked
 * on macOS. */
#if defined(__APPLE__)
void siel_activate_app(void *nsWindow);
#endif

/* C-level SIGSEGV backtrace handler (crash_handler.c). Install FIRST. */
void install_crash_handler(void);

/* --------------------------------------------------------------------- */
/* Keyboard -> engine.                                                   */
/*                                                                       */
/* Siriel's JxGRAF menu matcher (GAME.INC.choice_step) compares the      */
/* injected DOS key word:  word = (scan_code << 8) | ascii.              */
/* The LOW byte is the ASCII character, NOT the PS/2 make code. Arrows   */
/* have no ASCII (0), so UP=0x4800, DOWN=0x5000, LEFT=0x4b00,           */
/* RIGHT=0x4d00; ENTER=0x1c0d  ESC=0x011b  SPACE=0x3920. Release =       */
/* scan<<8 | 0x00. Printable chars come via GetCharPressed separately.   */
/* --------------------------------------------------------------------- */

static uint16_t dos_key_word(int key)
{
    switch (key) {
        case KEY_UP:       return 0x4800;
        case KEY_DOWN:     return 0x5000;
        case KEY_LEFT:     return 0x4b00;
        case KEY_RIGHT:    return 0x4d00;
        /* WASD -> arrow alias (gameplay convenience). The engine only reads
         * the scan code, so it sees exactly the same key as the arrow. */
        case KEY_W:        return 0x4800;
        case KEY_A:        return 0x4b00;
        case KEY_S:        return 0x5000;
        case KEY_D:        return 0x4d00;
        case KEY_HOME:     return 0x4700;
        case KEY_END:      return 0x4f00;
        case KEY_ENTER:
        case KEY_KP_ENTER: return 0x1c0d;
        case KEY_ESCAPE:   return 0x011b;
        case KEY_SPACE:    return 0x3920;
        case KEY_BACKSPACE: return 0x0e08;
        default:           return 0;
    }
}

/* Map a pressed Raylib KEY_* to a release/break DOS key word. A release has
 * bit 7 set in the scan byte, so e.g. RIGHT (scan 0x4d) -> 0xcd00; the
 * engine's get_keyboard sees klu=0xcd=205 (>=128) and clears Klx[77]. */
static uint16_t dos_release_word(int key)
{
    unsigned char scan;
    switch (key) {
        case KEY_UP:       scan = 0x48; break;
        case KEY_DOWN:     scan = 0x50; break;
        case KEY_LEFT:     scan = 0x4b; break;
        case KEY_RIGHT:    scan = 0x4d; break;
        case KEY_W:        scan = 0x48; break;
        case KEY_A:        scan = 0x4b; break;
        case KEY_S:        scan = 0x50; break;
        case KEY_D:        scan = 0x4d; break;
        case KEY_HOME:     scan = 0x47; break;
        case KEY_END:      scan = 0x4f; break;
        case KEY_ENTER:
        case KEY_KP_ENTER: scan = 0x1c; break;
        case KEY_ESCAPE:   scan = 0x01; break;
        case KEY_SPACE:    scan = 0x39; break;
        case KEY_BACKSPACE: scan = 0x0e; break;
        default:           return 0;
    }
    return (uint16_t)(((scan | 0x80) << 8) | 0x00);
}

/* Map a printable ASCII codepoint (from GetCharPressed) to a DOS key word
 * for text-entry sub-menus. Only letters + digits are supported. */
static uint16_t dos_word_for_char(int codepoint)
{
    if (codepoint < 32 || codepoint > 126) return 0;
    unsigned char c = (unsigned char)codepoint;
    unsigned char sc;

    if (c >= 'a' && c <= 'z')
        sc = (c == 'a') ? 0x1e : (unsigned char)(0x30 + (c - 'b'));
    else if (c >= 'A' && c <= 'Z') {
        unsigned char lc = (unsigned char)(c + 32);
        sc = (lc == 'a') ? 0x1e : (unsigned char)(0x30 + (lc - 'b'));
    }
    else if (c >= '1' && c <= '9')
        sc = (unsigned char)(0x02 + (c - '1'));
    else if (c == '0')
        sc = 0x0b;
    else
        return 0;

    return (uint16_t)((uint16_t)sc << 8 | c);
}

/* --------------------------------------------------------------------- */
/* In-process key ring (replaces the old shm key ring).                  */
/*                                                                       */
/* Raylib polls as fast as keys arrive and appends DOS key words here;   */
/* the engine-driving loop consumes AT MOST ONE per step, exactly like   */
/* the old engine side read one key per step from the shm ring. A ring   */
/* (not a single slot) means fast menu navigation never drops a key.     */
/* --------------------------------------------------------------------- */
#define KEY_RING_N 16
static uint16_t g_ring[KEY_RING_N];
static uint64_t g_ring_wr;
static uint64_t g_ring_rd;

static void ring_push(uint16_t word)
{
    if (g_ring_wr - g_ring_rd >= KEY_RING_N) return;   /* full: drop */
    g_ring[g_ring_wr % KEY_RING_N] = word;
    g_ring_wr++;
}

static int ring_empty(void)
{
    return g_ring_wr == g_ring_rd;
}

static uint16_t ring_pop(void)
{
    if (ring_empty()) return 0;
    uint16_t w = g_ring[g_ring_rd % KEY_RING_N];
    g_ring_rd++;
    return w;
}

/* --------------------------------------------------------------------- */
/* Quit signalling.                                                      */
/* --------------------------------------------------------------------- */
static volatile sig_atomic_t g_quit = 0;
static void on_sigint(int sig) { (void)sig; g_quit = 1; }

/* No DAT disk found at boot (g_num_disks == 0).  The engine can run its menus
 * without crashing (datx NULL-guards), but there is no game data to play, so
 * we surface a clear on-screen + stderr message instead of a silent / crashing
 * run.  Set after the first engine step, when state 0 has run load_basic_config. */
static int g_no_disk = 0;

static void install_sigint_handler(void)
{
#if defined(_WIN32)
    signal(SIGINT, on_sigint);
#else
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_handler = on_sigint;
    sigaction(SIGINT, &sa, NULL);
#endif
}

/* --------------------------------------------------------------------- */
/* Optional per-frame PPM dump for debugging (SIRIEL_DUMP_DIR=path).     */
/* Mirrors the old VID_SHM_DUMP hook but reads the framebuffer directly. */
/* --------------------------------------------------------------------- */
static void maybe_dump_ppm(long step)
{
    const char *dir = getenv("SIRIEL_DUMP_DIR");
    if (!dir) return;
    char path[256];
    snprintf(path, sizeof(path), "%s/frame_%04d.ppm", dir, (int)step);
    FILE *f = fopen(path, "wb");
    if (!f) return;
    fprintf(f, "P6\n%d %d\n255\n", SIRIEL_FW, SIRIEL_FH);
    fwrite(siriel_framebuffer(), 1, SIRIEL_FB_BYTES, f);
    fclose(f);
}

int main(void)
{
    /* --- engine lifecycle: init BEFORE signal handler (init resets it) --- */
    install_crash_handler();
    siriel_init();
    install_sigint_handler();      /* CTRL+C -> clean stop (after init) */

    /* Wall-clock throttle for the LIVE demo: the game clock is C-owned, so
     * slowing the step rate only stretches the demo in real time -- it does
     * NOT change game behaviour. Default ~30 steps/s; override with
     * SIRIEL_STEP_MS. Without this the engine burns the whole run in <1s. */
    long step_ms = 33;
    const char *env_ms = getenv("SIRIEL_STEP_MS");
    if (env_ms && atoi(env_ms) > 0) step_ms = atoi(env_ms);

    /* --- Raylib window (mirrors the proven host_window.c setup) --- */
    InitWindow(SIRIEL_FW, SIRIEL_FH, "Siriel 3.5  (single-process C + Raylib)");
    SetWindowMinSize(SIRIEL_FW, SIRIEL_FH);
    SetTargetFPS(60);

    /* Do NOT let ESC close the window: we read WindowShouldClose() at the top
     * of the loop and forward KEY_ESCAPE to the engine, so a closing ESC would
     * be dropped and never forwarded. Disable Raylib's exitKey to keep 0x011b
     * in the GetKeyPressed() queue. Window is still closed by hand (title-bar
     * button / Cmd+Q). */
    SetExitKey(KEY_NULL);

    /* macOS: promote the window to visible + KEY window so GLFW delivers
     * keystrokes. We do NOT register our own GLFW key callback (Raylib owns
     * input and exposes it via GetKeyPressed()). */
    void *wh = GetWindowHandle();
#if defined(__APPLE__)
    if (wh) siel_activate_app(wh);
#endif

    /* Texture we re-upload every step. */
    Image img;
    img.data = calloc(1, SIRIEL_FB_BYTES);
    img.width  = SIRIEL_FW;
    img.height = SIRIEL_FH;
    img.format = PIXELFORMAT_UNCOMPRESSED_R8G8B8;
    img.mipmaps = 1;
    Texture tex = LoadTextureFromImage(img);
    free(img.data);

    /* Track held keys so we can emit a release word the moment one is let
     * go -- otherwise the engine would see the key stuck pressed. */
    #define MAX_KEYS 512
    static unsigned char g_down[MAX_KEYS];
    int focus_frames = 300;   /* re-grab focus for the first few hundred frames */

    long long g_clock = 0;
    int state = -1, last_state = -1;
    long long frames = 0, step = 0;

    while (1) {
        /* Quit: CTRL+C, or the window closed (title-bar / Cmd+Q). */
        if (g_quit || WindowShouldClose()) {
            fprintf(stderr, "[siriel] quitting at step=%lld frames=%lld\n", step, frames);
            break;
        }

#if defined(__APPLE__)
        if (focus_frames > 0 && wh) siel_activate_app(wh);
        if (focus_frames > 0) focus_frames--;
#endif

        /* ---- Keyboard: poll Raylib, queue DOS key words into the ring ---- */
        int k;
        while ((k = GetKeyPressed()) > 0) {
            if ((unsigned)k < MAX_KEYS) g_down[(unsigned)k] = 1;
            uint16_t w = dos_key_word(k);
            if (w) ring_push(w);
        }
        {
            int i;
            for (i = 0; i < MAX_KEYS; i++) {
                if (g_down[(unsigned)i] && IsKeyReleased(i)) {
                    g_down[(unsigned)i] = 0;
                    uint16_t w = dos_release_word(i);
                    if (w) ring_push(w);
                }
            }
        }
        int ch;
        while ((ch = GetCharPressed()) > 0) {
            uint16_t w = dos_word_for_char(ch);
            if (w) {
                char buf[8];
                buf[0] = (char)ch; buf[1] = '\0';
                ring_push(w);
            }
        }

        /* ---- Engine tick: one key, then clock + step (proven order) ---- */
        if (!ring_empty()) {
            uint16_t kwd = ring_pop();
            fprintf(stderr, "[siriel] step=%lld feed key=0x%04x\n", step, (unsigned)kwd);
            siriel_press_key(kwd);
        }
        g_clock += 77;
        siriel_set_clock((int)g_clock);
        siriel_step();

        state = siriel_state();
        if (state != last_state) {
            fprintf(stderr, "[siriel] step=%lld state=%d\n", step, state);
            last_state = state;
        }

        /* Boot-time DAT scan has run (state 0 ran load_basic_config) by the
         * second step.  If no data disk was found, flag it once and tell the
         * user clearly -- the run would otherwise show an empty game / crash
         * on older builds.  g_level_dat stays NULL without a disk. */
        if (!g_no_disk && step >= 1 && g_num_disks == 0) {
            g_no_disk = 1;
            fprintf(stderr,
                "[siriel] WARNING: no SIRIEL3 data disk found in the current "
                "directory (need SIRIEL35.DAT / *.dat). No game data is "
                "available.\n");
        }

        maybe_dump_ppm((int)step);

        /* The run-loop reaches its terminal state (9) when the player Quits
         * from the main menu. Then stop. */
        if (state == 9) {
            fprintf(stderr, "[siriel] engine done (state=9) at step=%lld\n", step);
            break;
        }

        /* ---- Render: upload the core's framebuffer, then blit ---- */
        UpdateTexture(tex, siriel_framebuffer());   /* 24-bit R8G8B8, verbatim */

        BeginDrawing();
            ClearBackground((Color){ 18, 18, 22, 255 });
            /* Always draw the texture: it holds the last good frame, so we
             * never show a cleared background between engine steps. */
            DrawTexture(tex, 0, 0, WHITE);

            /* No-data-disk banner: clear, visible feedback so the user knows
             * why the game is empty instead of hunting a "haunting crash". */
            if (g_no_disk) {
                DrawText("NO SIRIEL3 DATA DISK FOUND", 150, 210, 24, RED);
                DrawText("Copy SIRIEL35.DAT / *.dat into this folder.", 90, 250, 16, WHITE);
            }
        EndDrawing();

        frames++;
        step++;

        /* Throttle the step rate so the live game plays out over time. */
        port_sleep_us((unsigned long long)(step_ms * 1000));
    }

    UnloadTexture(tex);
    CloseWindow();
    siriel_shutdown();
    fprintf(stderr, "[siriel] exit 0 (%lld frames)\n", frames);
    return 0;
}
