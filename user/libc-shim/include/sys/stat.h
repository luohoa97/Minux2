/* Part of Minux's C library. */
#pragma once

#include <sys/types.h>

/* There are no directories, so this does nothing and succeeds. */
int mkdir(const char *path, mode_t mode);
