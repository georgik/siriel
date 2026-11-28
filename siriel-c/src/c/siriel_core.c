/* =====================================================================
 * siriel_core.c  -  implementation of the siriel_core C API (see
 *                   siriel_core.h).
 *
 * This file is the ONLY place that knows about the engine's FPC-mangled
 * symbol names. It forwards each clean API call to the matching export of
 * the C-C engine (src/c/engine.c), which pins every entry point to its exact
 * FPC-mangled name with an __asm__ label, e.g.
 *
 *     void engine_init(void) __asm__("P$SIRIEL3_$$_ENGINE_INIT");
 *
 * Declaring `extern void P$SIRIEL3_$$_ENGINE_INIT(void);` here and calling it
 * works on every platform: the compiler appends the leading '_' on macOS /
 * ARM the same way engine.c's __asm__ label expects it, and uses no underscore
 * on Linux/ELF. So one source file, correct on Linux, macOS and Windows.
 *
 * Keeping these exports means the core stays a drop-in for the Pascal engine:
 * host_engine.c (the proven headless FPC-host) links unchanged either way.
 * ===================================================================== */
#include "siriel_core.h"

/* --- Pascal engine entry points (unit 'SIRIEL3', SI35.PAS) --- */
extern void             P$SIRIEL3_$$_ENGINE_INIT(void);
extern void             P$SIRIEL3_$$_ENGINE_STEP(void);
extern void             P$SIRIEL3_$$_ENGINE_SHUTDOWN(void);
extern void             P$SIRIEL3_$$_ENGINE_PRESS_KEY$WORD(unsigned short k);
extern void             P$SIRIEL3_$$_ENGINE_SET_CLOCK$LONGINT(int c);
extern unsigned char *  P$SIRIEL3_$$_ENGINE_BUFFER$$POINTER(void);
extern int              P$SIRIEL3_$$_ENGINE_GENERATION$$LONGINT(void);
extern int              P$SIRIEL3_$$_ENGINE_STATE$$LONGINT(void);

void siriel_init(void)
{
    P$SIRIEL3_$$_ENGINE_INIT();
}

void siriel_shutdown(void)
{
    P$SIRIEL3_$$_ENGINE_SHUTDOWN();
}

void siriel_step(void)
{
    P$SIRIEL3_$$_ENGINE_STEP();
}

void siriel_set_clock(int clock)
{
    P$SIRIEL3_$$_ENGINE_SET_CLOCK$LONGINT(clock);
}

void siriel_press_key(uint16_t dos_key)
{
    /* The engine stores the pending key and treats it as one menu choice on
     * the next siriel_step(). One word per step, matching the original. */
    P$SIRIEL3_$$_ENGINE_PRESS_KEY$WORD((unsigned short)dos_key);
}

const unsigned char *siriel_framebuffer(void)
{
    /* Returns @FrameRGB[0] -- 640x480x24, contiguous, ready to blit. */
    return (const unsigned char *)P$SIRIEL3_$$_ENGINE_BUFFER$$POINTER();
}

int siriel_state(void)
{
    return P$SIRIEL3_$$_ENGINE_STATE$$LONGINT();
}

int siriel_generation(void)
{
    return P$SIRIEL3_$$_ENGINE_GENERATION$$LONGINT();
}
