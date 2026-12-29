/* What `sound.rs` has for `sound.c` and `music.c`. */
#pragma once

#include <stdint.h>

#define MINUX_SOUND_RATE 48000

/* What to play. The service adds both up. */
#define MINUX_EFFECTS 0
#define MINUX_MUSIC 1
/* The most samples of each that can wait. */
#define MINUX_EFFECTS_AHEAD 2160
#define MINUX_MUSIC_AHEAD 8000

/* Returns 0 if there is no sound. */
int minux_sound_start(void);
/* How many samples to make now, so that there are enough until the next picture. */
int minux_sound_room(int kind);
/* The left and the right side of each sample. */
void minux_sound_play(int kind, int16_t (*samples)[2], int count);

/* What `music.c` has for `sound.c`. */

/* Makes the next part of the music, if there is any. */
void minux_music_update(void);
