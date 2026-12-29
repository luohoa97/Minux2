/* Doom's music. The files in `music/` read a song, and tell a sound chip from 1994 what
 * to play. Here is what is around that chip: its clock, and where its samples go. */

#include <stdint.h>
#include <string.h>

#include "doomtype.h"
#include "i_sound.h"
#include "opl.h"
#include "opl3.h"
#include "opl_queue.h"
#include "sound.h"

extern const music_module_t minux_opl_music;

static opl3_chip chip;

/* What to do at some later time. That's in microseconds of music, and stands still while
 * the music does. */
static opl_callback_queue_t *queue;
static uint64_t now;
/* What is left of a microsecond, in 1/MINUX_SOUND_RATE of it. */
static uint64_t rest;
static int is_paused;

opl_init_result_t OPL_Init(unsigned int port) {
    (void)port;
    OPL3_Reset(&chip, MINUX_SOUND_RATE);
    queue = OPL_Queue_Create();
    return OPL_INIT_OPL3;
}

void OPL_Shutdown(void) {
    if (queue != NULL) {
        OPL_Queue_Destroy(queue);
        queue = NULL;
    }
}

/* It's always the sound card's. */
void OPL_SetSampleRate(unsigned int rate) { (void)rate; }

void OPL_WriteRegister(int reg, int value) {
    OPL3_WriteRegBuffered(&chip, reg, value);
}

/* A new chip has zeros everywhere. */
void OPL_InitRegisters(int is_opl3) {
    for (int part = 0; part <= (is_opl3 ? 0x100 : 0); part += 0x100) {
        /* Silent. */
        for (int i = 0; i <= OPL_NUM_OPERATORS; i++) {
            OPL_WriteRegister(part | (OPL_REGS_LEVEL + i), 0x3f);
        }
    }
    OPL_WriteRegister(OPL_REG_WAVEFORM_ENABLE, 0x20);
    OPL_WriteRegister(OPL_REG_FM_MODE, 0x40);
    if (is_opl3) {
        OPL_WriteRegister(OPL_REG_NEW, 1);
    }
}

void OPL_SetCallback(uint64_t us, opl_callback_t callback, void *data) {
    OPL_Queue_Push(queue, callback, data, now + us);
}

void OPL_AdjustCallbacks(float factor) {
    OPL_Queue_AdjustCallbacks(queue, now, factor);
}

void OPL_ClearCallbacks(void) { OPL_Queue_Clear(queue); }

void OPL_SetPaused(int paused) { is_paused = paused; }

/* There is only one thread. */
void OPL_Lock(void) {}
void OPL_Unlock(void) {}

static int plays(void) {
    return queue != NULL && !is_paused && !OPL_Queue_IsEmpty(queue);
}

void minux_music_update(void) {
    static int16_t samples[MINUX_MUSIC_AHEAD][2];
    if (!plays()) {
        return;
    }
    int room = minux_sound_room(MINUX_MUSIC), count = 0;
    while (count < room && plays()) {
        /* Until the next note, or as much as there is room for. */
        uint64_t next = OPL_Queue_Peek(queue);
        uint64_t wait = next > now ? next - now : 0;
        uint64_t part = (wait * MINUX_SOUND_RATE + OPL_SECOND - 1) / OPL_SECOND;
        if (part > (uint64_t)(room - count)) {
            part = room - count;
        }
        if (part > 0) {
            OPL3_GenerateStream(&chip, samples[count], part);
        }
        count += part;
        rest += part * OPL_SECOND;
        now += rest / MINUX_SOUND_RATE;
        rest %= MINUX_SOUND_RATE;

        opl_callback_t callback;
        void *data;
        while (!OPL_Queue_IsEmpty(queue) && OPL_Queue_Peek(queue) <= now
               && OPL_Queue_Pop(queue, &callback, &data)) {
            callback(data);
        }
    }
    minux_sound_play(MINUX_MUSIC, samples, count);
}

/* Doom looks for the module under this name. */
static boolean start(void) {
    /* Without sound there is no need to read any songs. */
    if (!minux_sound_start()) {
        return false;
    }
    DG_music_module = minux_opl_music;
    return DG_music_module.Init();
}

static void nothing(void) {}
static void set_volume(int volume) { (void)volume; }
static void *add_song(void *data, int length) {
    (void)data, (void)length;
    return NULL;
}
static void remove_song(void *song) { (void)song; }
static void play(void *song, boolean again) { (void)song, (void)again; }
static boolean is_playing(void) { return false; }

/* Until `start`, and for good without sound. */
music_module_t DG_music_module = {
    .Init = start,
    .Shutdown = nothing,
    .SetMusicVolume = set_volume,
    .PauseMusic = nothing,
    .ResumeMusic = nothing,
    .RegisterSong = add_song,
    .UnRegisterSong = remove_song,
    .PlaySong = play,
    .StopSong = nothing,
    .MusicIsPlaying = is_playing,
};
