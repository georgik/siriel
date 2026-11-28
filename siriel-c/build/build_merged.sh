#!/usr/bin/env bash
# =====================================================================
# build_merged.sh - build the SINGLE-PROCESS Siriel 3.5 C-C app:
#                   out/cdrv  (pure C + Raylib, NO second process).
#
#   cdrv  =  engine core (engine.c + datx/load235/menu/game_menu/flic)
#          + siriel_core.c   (clean C-API wrapper over the FPC-mangled
#                             engine exports -- the "core library")
#          + siriel_window.c (Raylib window + engine-driving loop)
#          + crash_handler.c (SIGSEGV backtrace)
#
# This is the merged successor of the old two-process layout
# (cdrv_engine + cdrv_window + cdrv_run joined by POSIX shared memory).
# There is NO shared-memory segment, NO launcher, NO second process: the
# front-end calls siriel_step() and reads siriel_framebuffer() directly.
# That single-binary shape is what makes portable targets (WASM / mobile /
# ESP32) simple -- see wiki/modules/forward-path.md.
#
# Build:
#   1) out/cdrv_engine_cc is NOT needed anymore (the engine lives in here).
#   2) third-party/raylib/src/libraylib.a must be built (see build_raylib.sh).
#   3) link -> out/cdrv
#
# Cross-platform: platform-detects Darwin vs the rest and uses the Apple
# frameworks on macOS and the Linux GL/X11 stack elsewhere; -ldl is dropped
# on macOS (dlfcn lives in libSystem there). build_merged.sh therefore
# supersedes build_engine_c.sh + build_window_c.sh for the C-C app.
# =====================================================================
set -uo pipefail

BUILD="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$BUILD/.." && pwd)"
SRC="$ROOT/src"
C="$SRC/c"
OUT="$ROOT/out"
RAYLIB_SRC="$ROOT/third-party/raylib/src"
RAYLIB_A="$RAYLIB_SRC/libraylib.a"
mkdir -p "$OUT"

[ -f "$RAYLIB_A" ] || { echo "ERROR: $RAYLIB_A missing (build raylib first: $BUILD/build_raylib.sh)"; exit 1; }

command -v gcc >/dev/null 2>&1 && CC=gcc || CC=clang

# --- pre-flight: every source we compile must exist. A missing file
#     almost always means the clean-tree sync is incomplete (not a
#     build-script problem). Fail fast with a clear message instead of a
#     pile of "no input files" clang errors.
MISSING=0
for src in datx.c load235.c menu.c game_menu.c flic.c engine.c \
           siriel_core.c crash_handler.c sound.c siriel_window.c; do
    if [ ! -f "$C/$src" ]; then
        echo "ERROR: missing required source $C/$src (clean-tree sync incomplete?)"
        MISSING=1
    fi
done
# activate_macos.m is macOS-only. It lives at the CLEAN-TREE ROOT
# ($ROOT/activate_macos.m) -- make_clean_copy.sh copies it there (matching
# the source repo layout), NOT into src/c/.
if uname -s 2>/dev/null | grep -q Darwin && [ ! -f "$ROOT/activate_macos.m" ]; then
    echo "ERROR: missing required macOS source $ROOT/activate_macos.m (clean-tree sync incomplete?)"
    MISSING=1
fi
[ "$MISSING" -ne 0 ] && { echo "ERROR: aborting -- copy the missing file(s) into $C or re-run make_clean_copy.sh"; exit 1; }

echo "===== MERGED (pure C-C, single process): cdrv ====="

# --- engine core (the C-C replacement for SI35.PAS) ----------------------
$CC -O2 -I"$C" -c "$C/datx.c"        -o "$OUT/datx.o"        # DAT reader
$CC -O2 -I"$C" -c "$C/load235.c"     -o "$OUT/load235.o"     # load data disk
$CC -O2 -I"$C" -c "$C/menu.c"         -o "$OUT/menu.o"       # intro menu
$CC -O2 -I"$C" -c "$C/game_menu.c"    -o "$OUT/game_menu.o"  # menu-driven run-loop states
$CC -O2 -I"$C" -c "$C/flic.c"         -o "$OUT/flic.o"       # FLI/FLC intro decoder
$CC -O2 -I"$C" -c "$C/engine.c" -DSIRIEL_NO_MAIN -o "$OUT/engine.o"   # engine core (no main: siriel_window.c owns main())

# --- clean C-API wrapper (siriel_core.c) + SIGSEGV handler --------------
$CC -O2 -I"$C" -c "$C/siriel_core.c"  -o "$OUT/siriel_core.o"
$CC -O2 -I"$C" -c "$C/crash_handler.c" -o "$OUT/crash_handler.o"

# --- sound: SMIX/P$JXZVUK re-implementation (ALSA; graceful no-op) -----
# Compiled with -DHAS_ALSA only when pkg-config finds ALSA; otherwise
# sound.c still compiles (all ALSA paths behind #ifdef HAS_ALSA) and
# degrades to silent no-ops, so the engine builds everywhere.
SOUND_CFLAGS=""; SOUND_LIBS=""
if pkg-config --exists alsa 2>/dev/null; then
    SOUND_CFLAGS="-DHAS_ALSA"
    SOUND_LIBS="-lasound -lpthread"
    echo "sound: ALSA detected -> enabled"
elif uname -s 2>/dev/null | grep -q Darwin; then
    # macOS has no ALSA: fall back to Raylib's bundled miniaudio / Core
    # Audio backend.  Raylib is linked below; the -frameworks it needs for
    # audio (AudioToolbox / AudioUnit / CoreAudio) are added to $LINK.
    SOUND_CFLAGS="-DHAS_RAYLIB_AUDIO"
    echo "sound: macOS -> Raylib/miniaudio (Core Audio) backend"
else
    echo "sound: no backend -> silent no-op build"
fi
$CC -O2 -I"$C" -I"$RAYLIB_SRC" $SOUND_CFLAGS -c "$C/sound.c" -o "$OUT/sound.o"

# --- macOS window activation (Objective-C / AppKit) -------------------
# siel_activate_app() promotes the Raylib window to the KEY window so GLFW
# delivers keystrokes. macOS-only -- siriel_window.c references it only
# under #if defined(__APPLE__). Mirrors build_cdrv_shm.sh:93.
if uname -s 2>/dev/null | grep -q Darwin; then
    CC_OBJC="$CC"; command -v clang >/dev/null 2>&1 && CC_OBJC=clang
    # activate_macos.m lives at the clean-tree root, not in src/c/.
    $CC_OBJC -O2 -I"$C" -c "$ROOT/activate_macos.m" -o "$OUT/activate_macos.o"
    echo "activate_macos.o -> $(du -h "$OUT/activate_macos.o" | cut -f1)"
fi

# --- front-end: Raylib window + engine-driving loop (has main()) --------
$CC -O2 -I"$C" -I"$RAYLIB_SRC" -I"$RAYLIB_SRC/external/glfw/include" \
    -c "$C/siriel_window.c" -o "$OUT/siriel_window.o"
echo "siriel_window.o -> $(du -h "$OUT/siriel_window.o" | cut -f1)"

# --- link ---------------------------------------------------------------
# Linux links the system GL/X11 stack; macOS links the equivalent Apple
# frameworks. -ldl is dropped on macOS (dlfcn lives in libSystem there, so
# -ldl fails the link -- same reasoning as the old build scripts).
PLATFORM="$(uname -s 2>/dev/null || echo unknown)"
case "$PLATFORM" in
    Darwin*) echo "platform: macOS ($PLATFORM)";
             # AudioToolbox / AudioUnit / CoreAudio are required by raylib's
             # bundled miniaudio (Core Audio) backend so InitAudioDevice()
             # links and plays -- sound.c drives them when HAS_RAYLIB_AUDIO.
             LINK="-framework OpenGL -framework Cocoa -framework IOKit -framework CoreVideo -framework QuartzCore -framework AudioToolbox -framework AudioUnit -framework CoreAudio -lm -lpthread" ;;
    *)       echo "platform: $PLATFORM";
             LINK="-lGL -lm -lpthread -ldl -lX11 -lXcursor -lXrandr -lXi -lXinerama" ;;
esac

# Object order matters for static linking: objects that reference libraylib.a
# must come BEFORE it on the command line.
# sound.o is linked always (its ALSA paths are #ifdef-gated, so it is a
# silent no-op where ALSA is absent); activate_macos.o is macOS-only.
# $SOUND_LIBS (-lasound -lpthread) is empty on macOS and non-empty on Linux.
MERGED_OBJS="$OUT/crash_handler.o $OUT/datx.o $OUT/load235.o \
    $OUT/menu.o $OUT/game_menu.o $OUT/flic.o $OUT/engine.o \
    $OUT/siriel_core.o $OUT/siriel_window.o $OUT/sound.o"
uname -s 2>/dev/null | grep -q Darwin && MERGED_OBJS="$MERGED_OBJS $OUT/activate_macos.o"

$CC -O2 -I"$C" \
    $MERGED_OBJS \
    "$RAYLIB_A" \
    $LINK $SOUND_LIBS \
    -o "$OUT/cdrv"
echo "link_exit=$?"
[ -x "$OUT/cdrv" ] || { echo "ERROR: cdrv not produced"; exit 1; }

echo ""
echo "=== done (single binary: $OUT/cdrv) ==="
file "$OUT/cdrv" | cut -d, -f1-2
echo
echo "Run it with:   ./out/cdrv"
echo "Throttle:      SIRIEL_STEP_MS=20 ./out/cdrv     (steps/s = ~1000/VALUE)"
echo "Dump frames:   SIRIEL_DUMP_DIR=/tmp/siriel_dump ./out/cdrv"
