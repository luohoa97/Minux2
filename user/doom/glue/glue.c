/* The half of `main.rs` that needs Doom's own types. */

#include "doom.h"
#include "d_event.h"
#include "doomgeneric.h"
#include "doomtype.h"
#include "i_system.h"
#include "m_argv.h"

static pixel_t picture[DOOMGENERIC_RESX * DOOMGENERIC_RESY];
pixel_t *DG_ScreenBuffer = picture;

/* There is no network. */
boolean net_client_connected = false;
boolean drone = false;

void I_InitTimidityConfig(void) {}

/* From `d_main.c`. */
extern int show_endoom;

/* The left mouse button went down or up. */
void minux_button(int down) {
    event_t event = {.type = ev_mouse, .data1 = down};
    D_PostEvent(&event);
}

/* Loads the game and shows its first frames. */
void minux_start(int argc, char **argv, void (*quit)(void)) {
    myargc = argc;
    myargv = argv;
    /* The last page of the original, in DOS text mode. */
    show_endoom = 0;
    /* Doom runs the last one first, so this one runs when the rest is done. */
    I_AtExit(quit, false);
    D_DoomMain();
}
