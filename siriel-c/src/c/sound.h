/* =====================================================================
 * sound.h  -  C re-implementation of the Siriel 3.5 SOUND subsystem.
 *
 * The DOS game played its sound blocks through SMIX.PAS (a Sound Blaster
 * mixer) + JXZVUK.PAS (the sound-module interface).  Neither is portable
 * to a modern headless Linux/macOS build, so this unit re-implements the
 * JXZVUK surface that the C engine calls, on top of ALSA (Linux) instead
 * of a physical Sound Blaster DSP.
 *
 * The sound-block FORMAT is unchanged from the original DAT:
 *
 *   - blocks live inside the game DAT (default g_cfg.zvukovy_subor,
 *     e.g. CAULDRON.DAT / GBALL.DAT) and are keyed by their 8-char name
 *     (the Z-prefix marks audio: ZKUK, ZTUK, ZINC, ... "Zvuk" = sound).
 *   - the block bytes are the RAW 8-bit mono PCM, encrypted with a
 *     Caesar +2 shift (dekoduj(1,b) == b? b+2 : 0).  Decrypt once, then
 *     play.  No resampling is required for faithful playback -- the data
 *     is stored at SMIX's native DefSamplingRate = 11025 Hz.
 *   - the decrypted bytes are SIGNED 8-bit PCM (silence == 0, the wave
 *     is centred on 0).  We convert to signed 16-bit (<< 8) for the ALSA
 *     S16_LE output stream, exactly like siriel-macroquad's audio_test
 *     converter (which treats the bytes as `b as i8`).
 *
 * Playback is NON-BLOCKING: pust() queues the decoded samples and a small
 * background pump thread streams them to ALSA, so the paced movement loop
 * never stalls on a long sound block.  If ALSA cannot open a device (e.g.
 * a headless box) the whole subsystem degrades to silent no-ops.
 *
 * The exported names match the old no-op stubs they replace, so engine.c
 * and game_menu.c can drop their static stubs and call these directly.
 * ===================================================================== */
#ifndef SIRIEL_SOUND_H
#define SIRIEL_SOUND_H

/* JXZVUK surface -- called from engine.c / game_menu.c. */
void Initsbx(void);         /* autodetect + open the audio device        */
void LoadSounds(void);      /* load/decode every sound block into memory  */
void stop_all_sounds(void); /* stop any sound currently playing           */
void pust(int snd);         /* play sound index <snd> (fire and forget)   */
int  soundplaying(int num); /* true while a sound is actively draining    */
void pust_by_name(const char *name);  /* play the block named <name>    */
void pust2(int snd);        /* pust + key-flush (key handling is ours)    */
void pust_extra(int n);     /* variant trigger used for vec effects       */
/* reload block <meno_hlavy> into slot <num> from DAT <datfile>.
 * Faithful to jxzvuk.pas reload_sound(num, meno_suboru, meno_hlavy):
 * "NOSOUND" loads from MAIN.DAT (def_zvuk_sub); any other block name
 * loads from <datfile> (the level's zvukovy_subor). */
void reload_sound(int num, const char *datfile, const char *meno_hlavy);
void set_zvuk(int on);      /* master enable (mirrors the [ZVUK]=YES flag)*/
void set_numsounds(int n);  /* number of loaded sounds (default 16)       */
int  sound_enabled(void);   /* true while the master sound enable is on  */

#endif /* SIRIEL_SOUND_H */
