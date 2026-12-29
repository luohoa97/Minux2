/* What `sound.rs` has for `sound.c`. */
#pragma once

#include <stdint.h>

#define MINUX_SOUND_RATE 48000
/* The most samples that can be played at once. */
#define MINUX_SOUND_AT_ONCE 2160

/* Returns 0 if there is no sound. */
int minux_sound_start(void);
/* How many samples to make now, so that there are enough until the next picture. */
int minux_sound_room(void);
/* The left and the right side of each sample. */
void minux_sound_play(int16_t (*samples)[2], int count);
