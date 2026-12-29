/* Three files of `music/` are from a newer Doom than `source/`, and need some names that
 * this one doesn't have. */

#include <stdio.h>
#include <stdlib.h>

#include "doomtype.h"
#include "i_sound.h"
#include "i_system.h"

#define PACKED_STRUCT(...) struct __VA_ARGS__ __attribute__((packed))
#define M_fopen fopen
#define M_remove remove
/* Numbers with the highest byte first, on a computer with the lowest one there. */
#define SDL_SwapBE16 __builtin_bswap16
#define SDL_SwapBE32 __builtin_bswap32

static void *I_Realloc(void *old, size_t size) {
    void *new = realloc(old, size);
    if (new == NULL && size > 0) {
        I_Error("Doom has no memory left for %zu bytes of music", size);
    }
    return new;
}

/* The original's versions did some things in different ways. */
typedef enum {
    opl_doom1_1_666,
    opl_doom2_1_666,
    opl_doom_1_9,
} opl_driver_ver_t;
void I_SetOPLDriverVer(opl_driver_ver_t version);

/* `i_sound.h` has it too, but not as a constant. */
#define music_opl_module minux_opl_music

#include "../music/mus2mid.c"
#include "../music/midifile.c"
#include "../music/i_oplmusic.c"
