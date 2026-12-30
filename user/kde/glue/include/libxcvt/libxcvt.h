/* Stands in for libxcvt, which computes the timings of a monitor's signal. No signal is made
 * here, so only the size and the refresh rate matter. */
#pragma once

#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

#define LIBXCVT_MODE_FLAG_INTERLACE (1 << 0)

struct libxcvt_mode_info {
	uint32_t hdisplay, vdisplay;
	uint64_t dot_clock;
	uint16_t htotal, vtotal;
	uint32_t mode_flags;
};

static inline struct libxcvt_mode_info *
libxcvt_gen_mode_info(int width, int height, float refresh, bool reduced, bool interlaced)
{
	struct libxcvt_mode_info *mode = (struct libxcvt_mode_info *)calloc(1, sizeof *mode);

	mode->hdisplay = mode->htotal = width;
	mode->vdisplay = mode->vtotal = height;
	/* In kHz. */
	mode->dot_clock = width * height * refresh / 1000;
	return mode;
}
