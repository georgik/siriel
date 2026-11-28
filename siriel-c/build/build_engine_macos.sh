#!/usr/bin/env bash
# =====================================================================
# build_engine_macos.sh - build out/cdrv_engine_cc : the PURE C-C engine.
#
# macOS port of build_engine_c.sh. Builds the same "C-C" engine
# (src/c/engine.c) with NO Pascal / FPC at all.
#
# The C engine exports the EXACT FPC-mangled entry points that
# host_engine.c already calls (P$SIRIEL3_$$_ENGINE_* + U_$VIDBASE_$$_FRAMERGB
# via __asm__ labels), so host_engine.c and the two-process shm/window
# layout are UNCHANGED. This binary is the C-C replacement for
# cdrv_engine (the FPC build).
#
# Build:
#   1) compile fb_shm.c, crash_handler.c, host_engine.c, engine.c -> out/
#   2) link -> out/cdrv_engine_cc
#
# No Pascal objects, no raylib, no BGI stub -- the engine owns no window.
# The window (cdrv_window) and launcher (cdrv_run) are identical to the
# FPC build, so this script builds ONLY the engine.
#
# macOS notes (differences from the Linux build_engine_c.sh):
#   * CC auto-detects clang (macOS ships clang; gcc is usually absent).
#   * The Linux link passes -ldl. On macOS dlfcn/dlsym lives in libSystem
#     (libc) and modern Xcode has REMOVED libdl, so -ldl makes the linker
#     fail with "ld: library not found for -ldl". We therefore drop -ldl
#     on Darwin (see LDLIBS below).
#   * shm_open()/mmap()/backtrace()/dlsym() are all provided by libSystem
#     on macOS, so no extra flags are required for the POSIX path.
# =====================================================================
set -euo pipefail
BUILD="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$BUILD/.." && pwd)"
SRC="$ROOT/src"
C="$SRC/c"
OUT="$ROOT/out"
mkdir -p "$OUT"

# --- platform detection -------------------------------------------------
PLATFORM="$(uname -s 2>/dev/null || echo unknown)"
case "$PLATFORM" in
    Darwin*)
        echo "platform: macOS ($PLATFORM)"
        # dlfcn/dlsym is in libSystem on macOS; do NOT pass -ldl.
        LDLIBS=""
        ;;
    *)
        echo "platform: Linux/others ($PLATFORM)"
        LDLIBS="-ldl"
        ;;
esac

# clang is the default compiler on macOS; gcc is usually not installed.
command -v gcc >/dev/null 2>&1 && CC=gcc || CC=clang
echo "cc: $CC ($("$CC" --version 2>/dev/null | head -n1))"

echo "===== ENGINE (pure C-C): cdrv_engine_cc ====="
$CC -O2 -I"$C" -c "$C/fb_shm.c"       -o "$OUT/fb_shm.o"
$CC -O2 -I"$C" -c "$C/crash_handler.c" -o "$OUT/crash_handler.o"
$CC -O2 -I"$C" -c "$C/host_engine.c"  -o "$OUT/host_engine.o"
$CC -O2 -I"$C" -c "$C/datx.c"        -o "$OUT/datx.o"      # Phase A: DAT reader
$CC -O2 -I"$C" -c "$C/load235.c"     -o "$OUT/load235.o"   # Phase C: load data disk
$CC -O2 -I"$C" -c "$C/menu.c"         -o "$OUT/menu.o"     # Phase D: intro menu
$CC -O2 -I"$C" -c "$C/game_menu.c"    -o "$OUT/game_menu.o" # Phase D-2: menu-driven run-loop states
$CC -O2 -I"$C" -c "$C/flic.c"         -o "$OUT/flic.o"    # FLI/FLC decoder (intro animation)

# SOUND: re-implementation of the SMIX/P$JXZVUK subsystem.  The data format
# is unchanged (raw 8-bit PCM, Caesar+2, native 22025 Hz) so no resampling is
# needed.  Compiled with -DHAS_ALSA and linked against -lasound -lpthread
# only when ALSA is present; otherwise sound.c still compiles (all ALSA paths
# are behind #ifdef HAS_ALSA) and degrades to silent no-ops, so the engine
# builds everywhere.  macOS has no ALSA, so this is a silent no-op build here
# -- Initsbx/LoadSounds/pust/... still exist and link as no-ops.
SOUND_CFLAGS=""; SOUND_LIBS=""
if pkg-config --exists alsa 2>/dev/null; then
    SOUND_CFLAGS="-DHAS_ALSA"
    SOUND_LIBS="-lasound -lpthread"
    echo "sound: ALSA detected -> enabled"
else
    echo "sound: ALSA not found -> silent no-op build"
fi
$CC -O2 -I"$C" $SOUND_CFLAGS -c "$C/sound.c" -o "$OUT/sound.o"

$CC -O2 -I"$C" -c "$C/engine.c"       -o "$OUT/engine.o"

echo "=== exported engine_* symbols in engine.o ==="
nm "$OUT/engine.o" | grep -E 'T P\$SIRIEL3_\$\_|B U\$VIDBASE_\$\_' || true

echo "=== link -> out/cdrv_engine_cc (LDLIBS='${LDLIBS}') ==="
$CC -O2 -I"$C" \
    "$OUT/fb_shm.o" "$OUT/crash_handler.o" "$OUT/host_engine.o" \
    "$OUT/datx.o" "$OUT/load235.o" "$OUT/menu.o" "$OUT/game_menu.o" \
    "$OUT/flic.o" "$OUT/sound.o" "$OUT/engine.o" \
    -o "$OUT/cdrv_engine_cc" $LDLIBS $SOUND_LIBS
echo "link_exit=$?"
[ -x "$OUT/cdrv_engine_cc" ] || { echo "ERROR: cdrv_engine_cc not produced"; exit 1; }

echo "built $OUT/cdrv_engine_cc ($(du -h "$OUT/cdrv_engine_cc" | cut -f1))"
echo "done."
