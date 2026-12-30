/* Part of Minux's C library. */
#pragma once

#include <stdbool.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* For our libwayland: hands files over when someone drags them from one window to another.
 * Other programs don't need this. It works through the file picker, for programs with a line
 * `picker` in their file of needs. */

/* Whether this program can give and receive files. */
bool minux_drops_work(void);

/* Gives the files and directories in a `text/uri-list` to whoever gets the key, with the rights
 * that this program has there. Only call this after the drop. Skips what it doesn't have, or
 * what isn't in the user's own directory. Writes the 64 characters of the key, without a zero.
 * Returns 0, or -1 if there is nothing to give. */
int minux_drops_give(const char *list, size_t length, char *key);

/* Trades the key for the files, once. This program finds them at the paths where the other one
 * has them, until it ends. What it had there before stays. Returns 0 or -1. */
int minux_drops_receive(const char *key, size_t length);

#ifdef __cplusplus
}
#endif
