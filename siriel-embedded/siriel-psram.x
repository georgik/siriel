/* siriel-psram.x — PSRAM placement for the Siriel engine statics.
 *
 * The ESP32-S31 internal RAM is tiny (~442 KB: RAM 0x2F000000 + dram2_seg,
 * see esp-hal ld/esp32s31/memory.x) but the engine's flat globals need
 * ~2 MB (.siriel.bss: frame_rgb, g_flic_block, video_buffer, g_handle4,
 * g_te, anim, ar, fontik, palx, g_flic — tagged with
 * #[cfg_attr(feature = "no_std", link_section = ".siriel.bss")] in
 * siriel-rust/src/modules/engine_globals.rs).
 *
 * PSRAM (16 MB on this board) is mapped by the cache at the chip's
 * extmem_origin — 0x50000000 for ESP32-S31 (esp-hal property
 * `psram.extmem_origin`). The section is NOLOAD: the startup code does not
 * zero it, so siriel-embedded zeroes the whole range at boot (after PSRAM
 * init, before the engine touches it) — see zero_engine_bss() in
 * src/bin/main.rs.
 *
 * This fragment is passed as an extra `-T` script by build.rs; the linker
 * merges its MEMORY region + SECTIONS block with esp-hal's linkall.x.
 */

MEMORY {
    /* 16 MB octal PSRAM via cache (extmem_origin for ESP32-S31). */
    PSRAM : ORIGIN = 0x50000000, LENGTH = 0x1000000
}

SECTIONS {
    .siriel_bss (NOLOAD) : ALIGN(64) {
        _siriel_bss_start = ABSOLUTE(.);
        *(.siriel.bss)
        *(.siriel.bss.*)
        _siriel_bss_end = ABSOLUTE(.);
    } > PSRAM
}