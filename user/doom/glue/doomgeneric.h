/* What Doom's screen, keyboard and clock code needs from `main.rs`. */
#pragma once

#include <stdint.h>
#include <stdlib.h>

#define DOOMGENERIC_RESX 640
#define DOOMGENERIC_RESY 400

typedef uint32_t pixel_t;

extern pixel_t *DG_ScreenBuffer;

void DG_DrawFrame(void);
void DG_SleepMs(uint32_t ms);
uint32_t DG_GetTicksMs(void);
/* Returns whether there was a key. */
int DG_GetKey(int *pressed, unsigned char *key);
void DG_SetWindowTitle(const char *title);

/* In `d_main.c`. Runs the game for at least one 35th of a second. */
void doomgeneric_Tick(void);
