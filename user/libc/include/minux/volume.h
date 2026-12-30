/* Part of Minux's C library. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

/* For the desktop's control of the volume. These functions fail with EPERM in programs that
 * init's service list doesn't let change it. */

/* The number for everything together. */
#define MINUX_VOLUME_EVERYTHING 1
/* This level leaves everything as it is. Half of it sounds half as loud, and 1.5 times as much
 * is the loudest. */
#define MINUX_VOLUME_FULL 0x10000

struct minux_volume {
	/* 0 if nothing is at this place. */
	unsigned long number;
	/* How often anything changed so far, anywhere. */
	unsigned long changes;
	unsigned level;
	int muted;
	/* What the program calls itself, which nobody checks. */
	char name[33];
};

/* Place 0 is everything together, and those after it are programs that play sound. Returns 0,
 * or -1 with ENOENT after the last place, or ENODEV while there is no sound card. */
int minux_volume_look(unsigned place, struct minux_volume *volume);

/* Fails with ENOENT if that program is gone. */
int minux_volume_change(unsigned long number, unsigned level, int muted);

#ifdef __cplusplus
}
#endif
