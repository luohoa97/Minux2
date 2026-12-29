/* Part of Minux's C library. */
#pragma once

#include <stddef.h>
#include <sys/types.h>

ssize_t read(int file, void *to, size_t size);
ssize_t write(int file, const void *from, size_t size);
int close(int file);
int getpid(void);
