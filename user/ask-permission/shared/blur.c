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

/* Red, green and blue, which are 8 bits each. */
static uint32_t
part_of(uint32_t pixel, int part)
{
	return pixel >> (16 - 8 * part) & 0xff;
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
	for (int row = 0; row < rows; row++) {
		for (int column = 0; column < columns; column++) {
			struct color *block = &blocks[row * columns + column];
			int count = 0;

			for (int y = row * BLOCK; y < (row + 1) * BLOCK && y < height; y++)
				for (int x = column * BLOCK; x < (column + 1) * BLOCK && x < width;
				     x++, count++)
					for (int part = 0; part < 3; part++)
						block->part[part] += part_of(
							from[(size_t)y * from_row + x], part);
			/* 8 more bits, so that slow changes stay smooth. */
			for (int part = 0; part < 3; part++)
				block->part[part] = block->part[part] * 256 / count;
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

		above = above < 0 ? 0 : above;
		for (int x = 0; x < width; x++) {
			int left = (x + BLOCK / 2) / BLOCK - 1, across = (x + BLOCK / 2) % BLOCK;
			int right = left + 1 < columns ? left + 1 : columns - 1;
			uint32_t pixel = 0xff;

			left = left < 0 ? 0 : left;
			for (int part = 0; part < 3; part++) {
				uint32_t a = blocks[above * columns + left].part[part];
				uint32_t b = blocks[above * columns + right].part[part];
				uint32_t c = blocks[below * columns + left].part[part];
				uint32_t d = blocks[below * columns + right].part[part];
				uint32_t top = a * (BLOCK - across) + b * across;
				uint32_t bottom = c * (BLOCK - across) + d * across;
				uint32_t mean = (top * (BLOCK - down) + bottom * down) /
						(BLOCK * BLOCK);

				pixel = pixel << 8 | mean * LIGHT / 256 / 256;
			}
			to[(size_t)y * to_row + x] = pixel;
		}
	}
	free(blocks);
	free(other);
	return true;
}
