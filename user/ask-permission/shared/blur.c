/* SPDX-License-Identifier: MIT */
/* The blurred desktop behind a permission prompt. Compositors do this themselves, so that the
 * program with the prompt never sees what's really on the screen. */

#include "blur.h"

#include <stdlib.h>

/* The picture gets this much smaller first, so what a block had in it is gone for good. */
#define BLOCK 8
/* Then each block becomes the mean of so many around it, a few times. */
#define RADIUS 2
#define ROUNDS 3
/* How bright it stays, of 256. */
#define LIGHT 120

struct color {
	uint32_t part[3];
};

/* Red, green and blue, with enough room between them to add up a whole block. */
static uint64_t
parts_of(uint32_t pixel)
{
	return (uint64_t)(pixel & 0xff0000) << 24 | (uint64_t)(pixel & 0xff00) << 12 |
	       (pixel & 0xff);
}

/* The mean of a line of blocks with those around each. */
static void
spread(const struct color *from, struct color *to, int count, int step)
{
	for (int i = 0; i < count; i++) {
		for (int part = 0; part < 3; part++) {
			uint32_t sum = 0;

			for (int by = -RADIUS; by <= RADIUS; by++) {
				int at = i + by;

				at = at < 0 ? 0 : at >= count ? count - 1 : at;
				sum += from[at * step].part[part];
			}
			to[i * step].part[part] = sum / (2 * RADIUS + 1);
		}
	}
}

bool
minux_blur(const uint32_t *from, int from_row, uint32_t *to, int to_row, int width, int height)
{
	int columns = (width + BLOCK - 1) / BLOCK, rows = (height + BLOCK - 1) / BLOCK;
	struct color *blocks = calloc((size_t)columns * rows, sizeof *blocks);
	struct color *other = calloc((size_t)columns * rows, sizeof *other);

	if (!blocks || !other) {
		free(blocks);
		free(other);
		return false;
	}
	/* This takes the time of whoever waits for the compositor, so it adds all parts at once. */
	for (int row = 0; row < rows; row++) {
		for (int column = 0; column < columns; column++) {
			int left = column * BLOCK, top = row * BLOCK;
			int right = left + BLOCK < width ? left + BLOCK : width;
			int bottom = top + BLOCK < height ? top + BLOCK : height;
			uint32_t count = (right - left) * (bottom - top);
			uint64_t sum = 0;

			for (int y = top; y < bottom; y++)
				for (int x = left; x < right; x++)
					sum += parts_of(from[(size_t)y * from_row + x]);
			/* 8 more bits, so that slow changes stay smooth. */
			for (int part = 0; part < 3; part++)
				blocks[row * columns + column].part[part] =
					(uint32_t)(sum >> (40 - 20 * part) & 0xfffff) * 256 / count;
		}
	}
	for (int round = 0; round < ROUNDS; round++) {
		for (int row = 0; row < rows; row++)
			spread(blocks + row * columns, other + row * columns, columns, 1);
		for (int column = 0; column < columns; column++)
			spread(other + column, blocks + column, rows, columns);
	}
	for (int y = 0; y < height; y++) {
		/* Between the middles of the blocks above and below. */
		int above = (y + BLOCK / 2) / BLOCK - 1, down = (y + BLOCK / 2) % BLOCK;
		int below = above + 1 < rows ? above + 1 : rows - 1;
		uint32_t *line = to + (size_t)y * to_row;

		above = above < 0 ? 0 : above;
		/* The same from left to right, from the middle of one block to that of the next. */
		for (int column = -1; column < columns; column++) {
			int left = column < 0 ? 0 : column;
			int right = column + 1 < columns ? column + 1 : columns - 1;
			int start = column * BLOCK + BLOCK / 2;
			int32_t color[3], step[3];

			for (int part = 0; part < 3; part++) {
				int32_t a = blocks[above * columns + left].part[part];
				int32_t b = blocks[above * columns + right].part[part];
				int32_t c = blocks[below * columns + left].part[part];
				int32_t d = blocks[below * columns + right].part[part];

				a = (a * (BLOCK - down) + c * down) * LIGHT;
				b = (b * (BLOCK - down) + d * down) * LIGHT;
				color[part] = a * BLOCK;
				step[part] = b - a;
			}
			for (int x = start; x < start + BLOCK; x++) {
				/* The 8 bits from before, those of the light, and twice those of a block. */
				if (x >= 0 && x < width)
					line[x] = 0xff000000 | (uint32_t)(color[0] >> 22) << 16 |
						  (uint32_t)(color[1] >> 22) << 8 |
						  (uint32_t)(color[2] >> 22);
				for (int part = 0; part < 3; part++)
					color[part] += step[part];
			}
		}
	}
	free(blocks);
	free(other);
	return true;
}
