/* Doom's sound effects. Adds those that play at the same time up, and
 * passes the result on to `sound.rs`. */

#include <stdint.h>
#include <stdlib.h>

#include "deh_str.h"
#include "doomtype.h"
#include "i_sound.h"
#include "m_misc.h"
#include "sound.h"
#include "w_wad.h"
#include "z_zone.h"

/* Settings for a library that this doesn't use, but Doom keeps them in its file. */
int use_libsamplerate = 0;
float libsamplerate_scale = 0.65f;

#define CHANNELS 16

/* A position in a sound, in 1/65536 of its samples. */
#define ONE 65536

typedef struct {
    /* No sound means that nothing plays. */
    sfxinfo_t *sound;
    const uint8_t *samples;
    uint32_t length;
    uint64_t position;
    uint32_t step;
    int left, right;
} channel_t;

static channel_t channels[CHANNELS];
static boolean use_prefix;

static boolean start(boolean use_sfx_prefix) {
    use_prefix = use_sfx_prefix;
    return minux_sound_start() != 0;
}

static void stop(void) {}

static int find_lump(sfxinfo_t *sound) {
    char name[9];
    if (sound->link != NULL) {
        sound = sound->link;
    }
    M_snprintf(name, sizeof(name), use_prefix ? "ds%s" : "%s", DEH_String(sound->name));
    return W_GetNumForName(name);
}

/* The volume goes to 127, and 0 is left and 254 is right. */
static void set_place(int channel, int volume, int place) {
    if (channel >= 0 && channel < CHANNELS) {
        channels[channel].left = (254 - place) * volume / 127;
        channels[channel].right = place * volume / 127;
    }
}

static void stop_sound(int channel) {
    if (channel < 0 || channel >= CHANNELS || channels[channel].sound == NULL) {
        return;
    }
    int lump = channels[channel].sound->lumpnum;
    channels[channel].sound = NULL;
    for (int i = 0; i < CHANNELS; i++) {
        if (channels[i].sound != NULL && channels[i].sound->lumpnum == lump) {
            return;
        }
    }
    /* Doom may use its memory for something else now. */
    W_ReleaseLumpNum(lump);
}

static int start_sound(sfxinfo_t *sound, int channel, int volume, int place) {
    if (channel < 0 || channel >= CHANNELS) {
        return -1;
    }
    stop_sound(channel);
    /* A header of 8 bytes with a 3, the rate and the length, then 16 samples that only
     * the original needed, and as many at the end. */
    unsigned int size = W_LumpLength(sound->lumpnum);
    const uint8_t *lump = W_CacheLumpNum(sound->lumpnum, PU_STATIC);
    uint32_t rate = 0, length = 0;
    if (size >= 8 && lump[0] == 3 && lump[1] == 0) {
        rate = lump[2] | lump[3] << 8;
        length = lump[4] | lump[5] << 8 | lump[6] << 16 | (uint32_t)lump[7] << 24;
    }
    if (rate == 0 || length > size - 8 || length <= 48) {
        return -1;
    }
    channels[channel] = (channel_t){
        .sound = sound,
        .samples = lump + 8 + 16,
        .length = length - 32,
        .step = (uint64_t)rate * ONE / MINUX_SOUND_RATE,
    };
    set_place(channel, volume, place);
    return channel;
}

static boolean is_playing(int channel) {
    return channel >= 0 && channel < CHANNELS && channels[channel].sound != NULL;
}

/* Adds the next samples of a channel to `sums`. */
static void add(int number, int32_t (*sums)[2], int count) {
    channel_t *channel = &channels[number];
    for (int i = 0; i < count; i++) {
        uint32_t at = channel->position / ONE;
        if (at + 1 >= channel->length) {
            stop_sound(number);
            return;
        }
        /* Between two samples, it's a straight line from one to the other. */
        int part = channel->position % ONE / 256;
        int value = (channel->samples[at] - 128) * (256 - part)
            + (channel->samples[at + 1] - 128) * part;
        /* All of this is at most 127 * 256 * 254. */
        sums[i][0] += value * channel->left / 256;
        sums[i][1] += value * channel->right / 256;
        channel->position += channel->step;
    }
}

static int16_t limit(int32_t value) {
    return value > INT16_MAX ? INT16_MAX : value < INT16_MIN ? INT16_MIN : value;
}

static void update_effects(void) {
    static int32_t sums[MINUX_EFFECTS_AHEAD][2];
    static int16_t samples[MINUX_EFFECTS_AHEAD][2];
    int any = 0;
    for (int i = 0; i < CHANNELS; i++) {
        any |= channels[i].sound != NULL;
    }
    if (!any) {
        return;
    }
    int count = minux_sound_room(MINUX_EFFECTS);
    for (int i = 0; i < count; i++) {
        sums[i][0] = sums[i][1] = 0;
    }
    for (int i = 0; i < CHANNELS; i++) {
        if (channels[i].sound != NULL) {
            add(i, sums, count);
        }
    }
    for (int i = 0; i < count; i++) {
        samples[i][0] = limit(sums[i][0]);
        samples[i][1] = limit(sums[i][1]);
    }
    minux_sound_play(MINUX_EFFECTS, samples, count);
}

/* Doom calls this for every picture. */
static void update(void) {
    update_effects();
    minux_music_update();
}

static snddevice_t devices[] = {
    SNDDEVICE_SB,
    SNDDEVICE_PAS,
    SNDDEVICE_GUS,
    SNDDEVICE_WAVEBLASTER,
    SNDDEVICE_SOUNDCANVAS,
    SNDDEVICE_AWE32,
};

sound_module_t DG_sound_module = {
    .sound_devices = devices,
    .num_sound_devices = arrlen(devices),
    .Init = start,
    .Shutdown = stop,
    .GetSfxLumpNum = find_lump,
    .Update = update,
    .UpdateSoundParams = set_place,
    .StartSound = start_sound,
    .StopSound = stop_sound,
    .SoundIsPlaying = is_playing,
};
