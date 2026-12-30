/* Part of Minux's C library. */
#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Plays sound: 48000 samples in a second, each with the left and then the right speaker. The
 * program needs a line `sound` in its file of needs. Nothing here can listen. */

#define MINUX_SOUND_RATE 48000

typedef struct minux_sound minux_sound;

/* A new sound, which mixes with all others. Returns null with EPERM if the program may not
 * play, ENODEV if the computer can't, and EBUSY if too many play already. */
minux_sound *minux_sound_open(void);

/* Plays these after the ones before. Never waits, and returns how many of them it took, or
 * -1 if there is no sound any more. */
int minux_sound_play(minux_sound *sound, const int16_t (*samples)[2], int count);

/* How many samples wait to be played, or -1 as above. */
int minux_sound_waiting(minux_sound *sound);

/* Takes back what waits. */
void minux_sound_flush(minux_sound *sound);

/* Ends the sound, with what waits. */
void minux_sound_close(minux_sound *sound);

#ifdef __cplusplus
}
#endif
