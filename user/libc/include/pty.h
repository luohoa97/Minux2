/* Part of Minux's C library. */
#pragma once

#include <sys/ioctl.h>

#ifdef __cplusplus
extern "C" {
#endif

struct termios;

/* Makes the file from which a terminal reads what programs write, and to which it writes
 * what someone types. Nothing forks: init already started the program at the other end, and
 * the number that this returns doesn't belong to any. That program waits until the terminal
 * has a size. Only works once, and only in programs that may be a terminal. */
int forkpty(int *file, char *name, const struct termios *settings, const struct winsize *size);

#ifdef __cplusplus
}
#endif
