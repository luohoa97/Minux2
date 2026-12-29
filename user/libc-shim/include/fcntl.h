/* Part of Minux's C library. */
#pragma once

#define O_RDONLY 0

int open(const char *path, int flags, ...);
int fcntl(int file, int command, ...);
