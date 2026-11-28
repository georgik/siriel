/* =====================================================================
 * sound.c  -  C re-implementation of the Siriel 3.5 SOUND subsystem.
 *
 * See sound.h for the format notes.  In short: each sound block is the raw
 * 8-bit mono PCM stored in the game DAT, encrypted with a Caesar +2 shift,
 * and played at SMIX's native 11025 Hz.  We decrypt once, convert the
 * signed 8-bit samples to signed 16-bit, and stream them to ALSA.
 *
 * Why no resampling is needed: the original data is already at
 * SMIX.DefSamplingRate = 11025 Hz (confirmed by siriel-modern's
 * test_play_dat.pas: "8-bit PCM, 11025 Hz, mono", and by
 * siriel-macroquad's audio_test.rs which writes the DAT WAVs at 11025 Hz),
 * so playing it at that rate reproduces the original pitch and speed
 * exactly.  (Playing the same samples at 22025 Hz would be 2x too fast and
 * an octave higher -- that was the original "too fast" bug.)  Upsampling to
 * a modern rate (e.g. 44100 for mixing with music) would be OPTIONAL and is only
 * required if you want modern-rate output -- it is never required for
 * faithful playback, and the original decrypted PCM is kept as-is.
 *
 * The decode path is identical to what siriel-bevy's dat_extractor wrote
 * to the extracted GBALL .dat files under assets/audio/extracted/
 * (dekoduj +2, raw bytes) -- verified
 * byte-for-byte against those files.
 * ===================================================================== */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <errno.h>
#include <unistd.h>
#include <pthread.h>

#if defined(HAS_RAYLIB_AUDIO)
/* Raylib (miniaudio) audio backend -- macOS.  raylib.h pulls in the
 * AudioStream / InitAudioDevice / SetAudioStreamCallback surface we drive. */
#include "raylib.h"
#endif

#include "sound.h"
#include "datx.h"
#include "siriel.h"

#define MAX_SOUNDS 20
#define DEFAULT_NUM_SOUNDS 16
#define SND_RATE 11025            /* SMIX.DefSamplingRate -- native DAT rate  */

/* A sound block is at most a few hundred KB (ZSTART ~371 KB).  512 KB is
 * plenty for the raw (encrypted) block read out of the DAT. */
static unsigned char g_raw[512 * 1024];

/* Decoded 16-bit signed PCM, one slot per sound index. */
static int16_t *g_samp[MAX_SOUNDS];
static unsigned long g_n[MAX_SOUNDS];
static char         g_name[MAX_SOUNDS][16];

static int   g_sound_on = 0;    /* master enable (mirrors [ZVUK]=YES)    */
static int   g_num_sounds = DEFAULT_NUM_SOUNDS;

/* ---- ALSA playback backend (Linux / ALSA hosts) ---- */
#ifdef HAS_ALSA
#include <alsa/asoundlib.h>
static snd_pcm_t *g_pcm = NULL;
static char      g_snd_dev[64] = "default";
#endif

/* ---- Raylib / miniaudio (Core Audio) playback backend (macOS) ---- */
#if defined(HAS_RAYLIB_AUDIO)
/* raylib's own audio thread pulls frames through audio_stream_cb() below, so
 * this backend needs NO pump thread.  The callback mixes the active channels
 * (see mix_channels) each period: the protected background music plus any SFX
 * are summed together and each drains to its own end -- trailing silence
 * happens automatically once a channel's frames run out. */
static AudioStream   g_stream;
static int           g_stream_ready = 0;
static int           g_audio_init   = 0;
#endif

/* ---- multi-channel mixer (shared by both backends) -------------------
 * The original SMIX mixer could play several voices at once.  The C port
 * previously collapsed this to a single stream, so a new sound cut off
 * whatever was playing -- which killed the background music (the
 * level-start / main-menu cue on slot 5) the moment any short SFX (pickup,
 * …) fired.
 *
 * We now keep NCH independent channels and MIX all of them into the output
 * every period:
 *   - channel 0 is the PROTECTED music channel (slot MUSIC_SLOT).  Short
 *     SFX never preempt it, so the background music plays to its end.
 *   - channels 1..NCH-1 are SFX channels; a new SFX preempts the busiest
 *     free one.
 * Both backends just mix the active channels into their buffer each period.
 */
#define NCH        4
#define MUSIC_SLOT 5   /* slot 5 = level-start / main-menu background music */
typedef struct {
    int           active;         /* a sound is draining here          */
    const int16_t *ptr;            /* PCM still to play                 */
    unsigned long rem;             /* frames remaining                  */
    char          name[16];        /* name for [DBG-SND] logs           */
    int          logged_done;      /* log 'done' once per activation    */
} chan_t;
static chan_t g_ch[NCH];

/* Shared mutex: guards the channel array (read by mix_channels) and the ALSA
 * pump control flags.  Declared unconditionally so the helpers below can
 * reference it; only used when a backend is compiled in. */
static pthread_mutex_t g_snd_mutex = PTHREAD_MUTEX_INITIALIZER;

/* Mix every active channel into <out> (which the caller pre-clears to
 * silence), advancing each channel's cursor.  Saturation-mix so several
 * sounds summed never clip.  Called on the audio thread (Raylib callback /
 * ALSA pump), so it takes g_snd_mutex. */
static void mix_channels(int16_t *out, unsigned long frames)
{
    int c;
    pthread_mutex_lock(&g_snd_mutex);
    for (c = 0; c < NCH; c++) {
        chan_t *ch = &g_ch[c];
        if (!ch->active || !ch->ptr || ch->rem == 0) continue;
        {
            unsigned long n = frames < ch->rem ? frames : ch->rem;
            const int16_t *p = ch->ptr;
            unsigned long i;
            for (i = 0; i < n; i++) {
                int32_t acc = (int32_t)out[i] + (int32_t)p[i];
                if (acc >  32767) acc =  32767;
                if (acc < -32768) acc = -32768;
                out[i] = (int16_t)acc;
            }
            ch->ptr  += n;
            ch->rem  -= n;
            if (ch->rem == 0) {
                ch->active = 0;
                if (!ch->logged_done && getenv("DBG_SOUND"))
                    fprintf(stderr, "[DBG-SND] -> '%s' done\n",
                            ch->name[0] ? ch->name : "(empty)");
                ch->logged_done = 0;
            }
        }
    }
    pthread_mutex_unlock(&g_snd_mutex);
}

/* ---- background pump thread (ALSA backend only) ----
 * pust() only queues the pending sound (ptr + count) and signals this
 * thread, which then streams the frames out to ALSA so the caller never
 * blocks.  The Raylib backend pulls frames through a callback instead and
 * has no pump thread. */
#if defined(HAS_ALSA)
static pthread_t        g_pump;
static pthread_cond_t   g_snd_cond  = PTHREAD_COND_INITIALIZER;
static int              g_pump_running = 0;
#define ALSA_PERIOD 1024     /* one mix period == the ALSA period size  */
#endif

/* ---- debug: dump decoded sounds to WAV instead of playing ---- */
static const char *g_dump_dir;   /* set when SIRIEL_SOUND_DUMP is present   */

/* dekoduj(1,b): the Caesar +2 shift used by the DAT.  byte 0 stays 0. */
static unsigned char dekoduj2(unsigned char b)
{
    return (b == 0) ? 0 : (unsigned char)(b + 2);
}

/* decode_block(dat,name): load the block, decrypt, convert signed 8-bit ->
 * signed 16-bit.  Returns a malloc'd buffer and sets *out_n, or NULL. */
static int16_t *decode_block(const char *dat, const char *name,
                             unsigned long *out_n)
{
    int16_t *pcm;
    unsigned long n;
    int i;

    if (!dat || !name || !*name || !*dat) { *out_n = 0; return NULL; }

    /* dat_load_array zero-fills bufsz bytes, then copies the block's bytes
       in (chunked).  It returns the count read, or 0 if the block is
       missing / the DAT is absent. */
    n = (unsigned long)dat_load_array(dat, name, g_raw, sizeof(g_raw));
    if (n == 0) { *out_n = 0; return NULL; }

    pcm = (int16_t *)malloc(n * sizeof(int16_t));
    if (!pcm) { *out_n = 0; return NULL; }

    /* The decrypted bytes are SIGNED 8-bit PCM (silence == 0).  Map each
       sample to signed 16-bit at full scale (<< 8), exactly like the
       siriel-macroquad audio_test converter's `b as i8 as i16`. */
    for (i = 0; i < (int)n; i++) {
        unsigned char d = dekoduj2(g_raw[i]);
        signed char sb = (signed char)d;
        pcm[i] = (int16_t)(sb << 8);
    }
    *out_n = n;
    return pcm;
}

/* little-endian helpers for the 44-byte WAV header. */
static void put_u16_le(unsigned char *p, unsigned short v)
{ p[0] = (unsigned char)(v & 0xFF); p[1] = (unsigned char)((v >> 8) & 0xFF); }
static void put_u32_le(unsigned char *p, unsigned long v)
{
    p[0] = (unsigned char)(v & 0xFF);
    p[1] = (unsigned char)((v >> 8) & 0xFF);
    p[2] = (unsigned char)((v >> 16) & 0xFF);
    p[3] = (unsigned char)((v >> 24) & 0xFF);
}

/* write_wav(path, pcm, n, rate): 16-bit mono WAV helper (debug dump). */
static void write_wav(const char *path, const int16_t *pcm,
                      unsigned long n, unsigned int rate)
{
    FILE *f;
    unsigned int bytes_per_sec = rate * 2;   /* mono, 16-bit */
    unsigned char hdr[44];

    if (!pcm || n == 0) return;
    f = fopen(path, "wb");
    if (!f) return;

    /* RIFF header for interleaved S16_LE */
    memcpy(hdr, "RIFF", 4);
    put_u32_le(&hdr[4], 36 + (unsigned long)n * 2);
    memcpy(hdr + 8, "WAVE", 4);
    memcpy(hdr + 12, "fmt ", 4);
    put_u32_le(&hdr[16], 16);          /* fmt chunk size */
    put_u16_le(&hdr[20], 1);           /* PCM */
    put_u16_le(&hdr[22], 1);           /* mono */
    put_u32_le(&hdr[24], rate);        /* sample rate */
    put_u32_le(&hdr[28], bytes_per_sec);
    put_u16_le(&hdr[32], 2);           /* block align */
    put_u16_le(&hdr[34], 16);          /* bits per sample */
    memcpy(hdr + 36, "data", 4);
    put_u32_le(&hdr[40], (unsigned long)n * 2);
    fwrite(hdr, 1, 44, f);
    fwrite(pcm, 2, n, f);
    fclose(f);
}

/* ---- sound-name table (mirrors SI35.PAS:711-718 + the level's SNDX) ----
 *
 * The DOS engine builds the sound table once at game start:
 *   zvuky[1..8] := the CONFIG sound fields (snd_credit .. snd_change),
 *   zvuky[9..]  := the level's SNDX replacement sounds.
 * Then pust(k) plays the block named for index k.  We rebuild the same
 * table here (0-based) before decoding. */
static void build_sound_table(void)
{
    const char *credit  = g_cfg.snd_credit[0]    ? g_cfg.snd_credit    : "";
    const char *zober   = g_cfg.snd_zober[0]     ? g_cfg.snd_zober     : "";
    const char *port    = g_cfg.snd_port[0]      ? g_cfg.snd_port      : "";
    const char *fireball= g_cfg.snd_fireball[0]  ? g_cfg.snd_fireball  : "";
    const char *fir     = g_cfg.snd_fir[0]       ? g_cfg.snd_fir       : "";
    const char *change  = g_cfg.snd_change[0]    ? g_cfg.snd_change    : "";

    /* SI35.PAS:711-718 (0-based: indices 0..7) */
    strncpy(g_name[0],  credit,  15);
    strncpy(g_name[1],  zober,   15);
    strncpy(g_name[2],  port,    15);
    strcpy (g_name[3],  "NOSOUND");   /* nos */
    strncpy(g_name[4],  fireball,15);
    strcpy (g_name[5],  "NOSOUND");   /* nos */
    strncpy(g_name[6],  fir,     15);
    strncpy(g_name[7],  change,  15);

    /* Level SNDX replacement sounds.  The C port stores them at
       g_cfg.zvuky[m+basic_snd] (basic_snd=8), i.e. indices 8..16 -- but the
       C zvuky[] array only has 17 slots (indices 0..16), so bound the loop
       to the array size (not MAX_SOUNDS) to stay in bounds. */
    {
        int m, max_idx = (int)(sizeof(g_cfg.zvuky) / sizeof(g_cfg.zvuky[0]));
        for (m = 0; m + 8 < max_idx; m++) {
            if (g_cfg.zvuky[m + 8][0])
                strncpy(g_name[m + 8], g_cfg.zvuky[m + 8], 15);
            else
                g_name[m + 8][0] = '\0';
        }
        for (; m < MAX_SOUNDS; m++)
            g_name[m][0] = '\0';
    }
}

/* ===================================================================== */
/* soundplaying(num): whether an SFX channel is currently draining.  The C
 * port now drives NCH mixed channels (see mix_channels); the background music
 * lives on the protected channel 0 and is intentionally IGNORED here, so the
 * credit-sound retrigger guard in vypis_skore()'s `not soundplaying(0)` still
 * fires on top of the music -- exactly the DOS intent (sound 0 was a specific
 * SFX voice, not the music).  Faithful for the score display: while any SFX
 * plays the credit chime is suppressed, but the music keeps going. */
int soundplaying(int num)
{
#if defined(HAS_ALSA) || defined(HAS_RAYLIB_AUDIO)
    pthread_mutex_lock(&g_snd_mutex);
    int p = 0, c;
    for (c = 1; c < NCH && !p; c++) p = g_ch[c].active;   /* SFX channels */
    pthread_mutex_unlock(&g_snd_mutex);
    (void)num;
    return p;
#else
    (void)num;
    return 0;   /* no backend -> nothing is ever playing */
#endif
}

void set_zvuk(int on)      { g_sound_on = on ? 1 : 0; }
void set_numsounds(int n)  { if (n > 0 && n < MAX_SOUNDS) g_num_sounds = n; }
int  sound_enabled(void)   { return g_sound_on; }

/* --------------------------------------------------------------------- */
void LoadSounds(void)
{
    const char *dat;
    int k;

    if (getenv("DBG_SOUND"))
        fprintf(stderr, "[DBG-SND] LoadSounds: cfg_present=%d zvuk=%d snd_zober='%s' zvukovy_subor='%s' g_level_dat='%s'\n",
                g_cfg.cfg_present, g_cfg.zvuk, g_cfg.snd_zober, g_cfg.zvukovy_subor,
                (g_level_dat ? g_level_dat : "(null)"));

    /* No options file -> assume sound is enabled even though g_cfg.zvuk
       defaults to 0. When the file IS present, honour [ZVUK]. */
    g_sound_on = g_cfg.cfg_present ? g_cfg.zvuk : 1;
    if (!g_sound_on) return;

    /* Which DAT holds the sound blocks?  The level's [SND] value, falling
       back to the game DAT.  MAIN.DAT holds the NOSOUND block. */
    dat = g_cfg.zvukovy_subor;
    if (!dat || !*dat) dat = g_level_dat ? g_level_dat : "MAIN.DAT";

    build_sound_table();

    for (k = 0; k < g_num_sounds && k < MAX_SOUNDS; k++) {
        const char *name = g_name[k][0] ? g_name[k] : "NOSOUND";
        g_samp[k] = decode_block(dat, name, &g_n[k]);
    }

    if (getenv("DBG_SOUND")) {
        fprintf(stderr, "[SOUND] loaded %d blocks from '%s'\n", g_num_sounds, dat);
        for (k = 0; k < g_num_sounds && k < MAX_SOUNDS; k++)
            fprintf(stderr, "[SOUND]   [%d] %-10s %ld samples (%.2fs)\n",
                    k, g_name[k][0] ? g_name[k] : "(empty)",
                    g_n[k], (double)g_n[k] / SND_RATE);
    }
}

/* --------------------------------------------------------------------- */
static void dump_if_needed(int k, const int16_t *pcm, unsigned long n)
{
    if (!g_dump_dir || !pcm || n == 0) return;
    {
        char path[512];
        snprintf(path, sizeof(path), "%s/snd_%02d_%s.wav",
                 g_dump_dir, k, g_name[k][0] ? g_name[k] : "nos");
        write_wav(path, pcm, n, SND_RATE);
    }
}

#ifdef HAS_ALSA
/* Background pump: mixes the active channels into a period buffer and streams
 * it to ALSA so pust() stays non-blocking.  The mix is re-read every period,
 * so new / stopped channels take effect on the next period -- no per-sound
 * queue needed.  A new sound does NOT interrupt the protected music channel. */
static void *pump_thread(void *arg)
{
    void *ret = NULL;
    int16_t buf[ALSA_PERIOD * 2];   /* one period of S16_LE interleaved  */
    struct timespec ts;
    (void)arg;
    while (1) {
        pthread_mutex_lock(&g_snd_mutex);
        if (!g_pump_running) { pthread_mutex_unlock(&g_snd_mutex); return NULL; }
        clock_gettime(CLOCK_MONOTONIC, &ts);
        ts.tv_nsec += 200000;                       /* wake ~every 200 ms */
        if (ts.tv_nsec >= 1000000000) { ts.tv_sec++; ts.tv_nsec -= 1000000000; }
        while (!g_pump_running)
            pthread_cond_timedwait(&g_snd_cond, &g_snd_mutex, &ts);
        pthread_mutex_unlock(&g_snd_mutex);
        if (!g_pump_running) break;

        memset(buf, 0, sizeof(buf));
        mix_channels(buf, ALSA_PERIOD);
        if (g_pcm) {
            snd_pcm_uframes_t w = snd_pcm_writei(g_pcm, buf, ALSA_PERIOD);
            if (w < 0) snd_pcm_recover(g_pcm, (int)w, 1);
        }
    }
    return ret;
}
#endif

#if defined(HAS_RAYLIB_AUDIO)
/* Raylib audio callback.
 *
 * raylib's OWN audio thread calls this whenever it needs more frames -- this
 * is the intended streaming design, so there is no background thread and no
 * IsAudioStreamProcessed() polling.  We mix every active channel into the
 * supplied buffer each call (see mix_channels), so several sounds -- the
 * protected background music plus any SFX -- are summed together and each
 * drains to its own end.  Once a channel's frames run out it goes silent and
 * frees its slot, so the rolling buffer never loops a sound's own tail.
 *
 * The channel array is written by pust() on the game thread and read/advanced
 * here on raylib's thread, so mix_channels takes g_snd_mutex. */
static void audio_stream_cb(void *buffer, unsigned int frames)
{
    int16_t *out = (int16_t *)buffer;
    memset(out, 0, frames * sizeof(int16_t));   /* base silence */
    mix_channels(out, frames);
}

/* Initialise the shared raylib audio device + stream.  Returns 1 on success. */
static int snd_raylib_init(void)
{
    if (!g_audio_init) {
        InitAudioDevice();
        g_audio_init = 1;
    }
    if (!IsAudioDeviceReady()) return 0;
    g_stream = LoadAudioStream(SND_RATE, 16, 1);
    if (!IsAudioStreamValid(g_stream)) return 0;
    SetAudioStreamBufferSizeDefault(1024);
    SetAudioStreamCallback(g_stream, audio_stream_cb);
    PlayAudioStream(g_stream);
    g_stream_ready = 1;
    return 1;
}
#endif

/* --------------------------------------------------------------------- */
void Initsbx(void)
{
    /* No options file -> assume sound is enabled even though g_cfg.zvuk
       defaults to 0. When the file IS present, honour [ZVUK]. */
    g_sound_on = g_cfg.cfg_present ? g_cfg.zvuk : 1;
    if (!g_sound_on) {
#ifdef HAS_ALSA
        g_pcm = NULL;
        g_pump_running = 0;
#elif defined(HAS_RAYLIB_AUDIO)
        g_stream_ready = 0;
        g_audio_init   = 0;
        {
            int c;
            for (c = 0; c < NCH; c++) { g_ch[c].active = 0; g_ch[c].rem = 0; g_ch[c].ptr = NULL; g_ch[c].logged_done = 0; }
        }
#endif
        return;
    }

    g_dump_dir = getenv("SIRIEL_SOUND_DUMP");
    {
        const char *dev = getenv("SIRIEL_SOUND_DEV");
        if (dev && *dev) {
#ifdef HAS_ALSA
            snprintf(g_snd_dev, sizeof(g_snd_dev), "%s", dev);
#elif defined(HAS_RAYLIB_AUDIO)
            /* Raylib selects the default playback device; the env var is
             * ignored here (kept for API parity with the ALSA path). */
#endif
            (void)dev;
        }
    }

#ifdef HAS_ALSA
    if (snd_pcm_open(&g_pcm, g_snd_dev, SND_PCM_STREAM_PLAYBACK, 0) < 0) {
        g_pcm = NULL;                 /* no device -> silent, no crash */
        return;
    }

    {
        snd_pcm_hw_params_t *params;
        unsigned int rate = SND_RATE, buffer_time = 200000;  /* 200 ms */
        snd_pcm_uframes_t period = 1024;
        unsigned int channels = 1;

        snd_pcm_hw_params_malloc(&params);
        snd_pcm_hw_params_any(g_pcm, params);
        snd_pcm_hw_params_set_access(g_pcm, params,
                                     SND_PCM_ACCESS_RW_INTERLEAVED);
        snd_pcm_hw_params_set_format(g_pcm, params, SND_PCM_FORMAT_S16_LE);
        rate = SND_RATE;
        snd_pcm_hw_params_set_rate_near(g_pcm, params, &rate, 0);
        snd_pcm_hw_params_set_channels(g_pcm, params, channels);
        snd_pcm_hw_params_set_period_size_near(g_pcm, params,
                                               &period, 0);
        snd_pcm_hw_params_set_buffer_time_near(g_pcm, params,
                                                 &buffer_time, 0);
        if (snd_pcm_hw_params(g_pcm, params) < 0) {
            snd_pcm_close(g_pcm);
            g_pcm = NULL;
            return;
        }
        snd_pcm_hw_params_free(params);
        /* The pump thread drives blocking writes. */
        snd_pcm_nonblock(g_pcm, 0);

        g_pump_running = 1;
        if (pthread_create(&g_pump, NULL, pump_thread, NULL) != 0) {
            g_pump_running = 0;     /* no thread -> pust() falls back */
        } else {
            pthread_detach(g_pump);
        }
    }
#endif

#if defined(HAS_RAYLIB_AUDIO)
    /* macOS: initialise the shared raylib audio device + stream once.
     * raylib's own audio thread then pulls frames through the callback, so
     * there is no pump thread to start. */
    if (!snd_raylib_init()) {
        /* No audio device available -> silent, no crash. */
        return;
    }
#endif
    /* No-backend build: g_pcm/g_pump do not exist here.  The
       SIRIEL_SOUND_DUMP path in pust() still works; otherwise pust() is a
       silent no-op. */
}

/* --------------------------------------------------------------------- */
/* Channel helpers (multi-channel mixer).  The protected channel 0 holds the
 * background music (slot MUSIC_SLOT); channels 1..NCH-1 hold SFX.           */

/* Stop every SFX (non-protected) channel.  Used by reload_sound() so a
 * freshly reloaded block starts on a clean channel -- the protected music
 * channel is left running so background music is never cut by an SFX reload. */
static void stop_sfx_channels(void)
{
    int c;
    for (c = 1; c < NCH; c++) {
        g_ch[c].active    = 0;
        g_ch[c].rem       = 0;
        g_ch[c].ptr       = NULL;
        g_ch[c].logged_done = 0;
    }
}

/* Stop the protected music channel.  Only called when the music slot itself
 * is being reloaded, so the new music can start clean. */
static void stop_music(void)
{
    g_ch[0].active    = 0;
    g_ch[0].rem       = 0;
    g_ch[0].ptr       = NULL;
    g_ch[0].logged_done = 0;
}

/* Point a channel at a fresh sound.  The music slot (MUSIC_SLOT) always uses
 * the protected channel 0 (never preempted by SFX).  A normal SFX takes a
 * free SFX channel, preempting the busiest one if all are busy.  The caller
 * holds g_snd_mutex. */
static void ch_play(int snd, const int16_t *ptr, unsigned long n, const char *name)
{
    int c;
    chan_t *ch = NULL;
    chan_t *best = NULL;
    if (snd == MUSIC_SLOT) {
        /* music: always the protected channel (restart if already playing) */
        ch = &g_ch[0];
    } else {
        for (c = 1; c < NCH; c++) {
            if (!g_ch[c].active) { ch = &g_ch[c]; break; }   /* first free */
            if (!best || g_ch[c].rem > best->rem) best = &g_ch[c];
        }
        if (!ch) ch = best;          /* none free -> preempt the busiest */
    }
    ch->active    = 1;
    ch->ptr       = ptr;
    ch->rem       = n;
    ch->name[0]   = '\0';
    if (name && *name) { strncpy(ch->name, name, sizeof(ch->name) - 1); ch->name[sizeof(ch->name) - 1] = '\0'; }
    ch->logged_done = 0;
}

void stop_all_sounds(void)
{
    /* Only the SFX channels are stopped: the protected background-music
     * channel is left running so a reload never cuts the music. */
    pthread_mutex_lock(&g_snd_mutex);
    stop_sfx_channels();
    pthread_mutex_unlock(&g_snd_mutex);
}

/* --------------------------------------------------------------------- */
void pust(int snd)
{
    if (snd < 0 || snd >= g_num_sounds || snd >= MAX_SOUNDS) return;

    /* Debug dump mode: write the decoded sound to a WAV and return. */
    if (g_dump_dir) {
        dump_if_needed(snd, g_samp[snd], g_n[snd]);
        return;
    }

    {
        const int16_t *ptr = g_samp[snd];
        unsigned long n = g_n[snd];
        const char *nm = g_name[snd][0] ? g_name[snd] : NULL;

#ifdef HAS_ALSA
        if (!g_pcm || !ptr || n == 0) return;   /* no device / empty block */
        /* A new sound takes a channel; the protected music channel is never
         * preempted, so background music keeps playing while SFX fire. */
        pthread_mutex_lock(&g_snd_mutex);
        ch_play(snd, ptr, n, nm);
        pthread_mutex_unlock(&g_snd_mutex);
        /* Wake the pump so it re-mixes the new channel next period. */
        pthread_cond_signal(&g_snd_cond);
#elif defined(HAS_RAYLIB_AUDIO)
        if (!g_stream_ready || !ptr || n == 0) return;
        pthread_mutex_lock(&g_snd_mutex);
        ch_play(snd, ptr, n, nm);
        pthread_mutex_unlock(&g_snd_mutex);
#else
        (void)ptr; (void)n; (void)nm;           /* no backend -> silent */
#endif
        if (getenv("DBG_SOUND"))
            fprintf(stderr,
                    "[DBG-SND] play idx=%d '%s' %ld samples (%.2fs)\n",
                    snd, g_name[snd][0] ? g_name[snd] : "(empty)",
                    n, (double)n / SND_RATE);
    }
}

void pust2(int snd)     { pust(snd); }   /* key flush is handled elsewhere */
void pust_extra(int n)  { pust(n); }

/* --------------------------------------------------------------------- */
/* pust_by_name -- play the sound whose block NAME is <name>.  Used by the
 * FLI intro (play_ani passes "<FLIBLOCK>,<SND>" where SND is a block name
 * such as ZAI1).  Looks the name up in the decoded table and plays it. */
void pust_by_name(const char *name)
{
    int k;
    if (!name || !*name) return;
    for (k = 0; k < g_num_sounds && k < MAX_SOUNDS; k++)
        if (g_name[k][0] && strcmp(g_name[k], name) == 0) { pust(k); return; }
}

/* --------------------------------------------------------------------- */
/* reload_sound -- JXZVUK.PAS reload_sound(num, meno_suboru, meno_hlavy).
 *
 * Faithful to the DOS + modern Pascal surface:
 *   - master guard: if sound is disabled ([ZVUK]=NO) do nothing.
 *   - bounds: num must be < Max_NumSounds (== MAX_SOUNDS == 20).
 *   - free the old block in slot <num>.
 *   - if <meno_hlavy> = "NOSOUND" load from MAIN.DAT (def_zvuk_sub),
 *     otherwise load from the level's zvukovy_subor.
 *   - decode the block named <meno_hlavy> into slot <num>.
 *
 * The passed <datfile> is intentionally ignored: the Pascal routine always
 * rewrites <meno_suboru> to either def_zvuk_sub or zvukovy_subor before
 * loading (jxzvuk.pas:207-211), so a caller's DAT argument never reaches the
 * decoder -- every call site passes g_cfg.zvukovy_subor anyway. */
void reload_sound(int num, const char *datfile, const char *meno_hlavy)
{
    const char *dat;

    (void)datfile;   /* Pascal rewrites meno_suboru before loading */

    if (!g_sound_on) return;                 /* if not zvuk then Exit */
    if (num < 0 || num >= MAX_SOUNDS) return;/* num >= Max_NumSounds  */

    /* Stop SFX playback, then free the old block in this slot.  Reloading the
     * music slot (slot 5) also stops the protected music so the new cue can
     * start clean -- a normal SFX reload must NOT touch the background music.
     * With the multi-channel mixer this no longer clobbers the intro/music
     * cue that play_ani() / the level-start hook queued. */
    stop_all_sounds();
    if (num == MUSIC_SLOT) stop_music();
    if (g_samp[num]) { free(g_samp[num]); g_samp[num] = NULL; }
    g_n[num] = 0;

    /* Load new sound: NOSOUND -> MAIN.DAT (def_zvuk_sub), else zvukovy_subor.
       An empty block name decodes to nothing (decode_block returns NULL). */
    if (meno_hlavy && *meno_hlavy && strcmp(meno_hlavy, "NOSOUND") != 0)
        dat = g_cfg.zvukovy_subor;
    else
        dat = "MAIN.DAT";                    /* def_zvuk_sub */

    if (!dat || !*dat) dat = g_level_dat ? g_level_dat : "MAIN.DAT";

    g_samp[num] = decode_block(dat, meno_hlavy, &g_n[num]);
    /* Keep the debug / lookup label in sync with the block actually loaded
       into this slot.  build_sound_table() only stamped the *default* name
       (slot 3 and slot 5 are NOSOUND in the table), but reload_sound() reuses
       them for many named blocks (FLI intro, strata, succes, acces, theend,
       the intro / level-start sounds, …).  Without this the [DBG-SND] play
       line mislabels the slot 'NOSOUND' even though real audio plays. */
    if (num >= 0 && num < MAX_SOUNDS && meno_hlavy && *meno_hlavy &&
        strcmp(meno_hlavy, "NOSOUND") != 0)
        strncpy(g_name[num], meno_hlavy, 15);
}
