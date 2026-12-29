/* SPDX-License-Identifier: MIT */
#pragma once

#include <stdbool.h>
#include <stdint.h>

/* Copies a picture so blurred and dark that nobody can read what's on it. Rows are in pixels.
 * Returns whether there was memory for it. */
bool
minux_blur(const uint32_t *from, int from_row, uint32_t *to, int to_row, int width, int height);
