/* There is no music yet. */

#include <stddef.h>

#include "doomtype.h"
#include "i_sound.h"

static boolean start(void) { return false; }
static void nothing(void) {}
static void set_volume(int volume) { (void)volume; }
static void *add_song(void *data, int length) {
    (void)data, (void)length;
    return NULL;
}
static void remove_song(void *song) { (void)song; }
static void play(void *song, boolean again) { (void)song, (void)again; }
static boolean is_playing(void) { return false; }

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
