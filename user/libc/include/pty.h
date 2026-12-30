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

/* Makes a terminal for programs that this one starts: the file for the terminal's side, and
 * the one for the other side, with its name. What posix_spawn starts with the other side as
 * file 0 is in that terminal. Nobody can read or write that file in here. */
int openpty(int *terminal, int *other, char *name, const struct termios *settings,
            const struct winsize *size);

/* The name of the other side. On Linux, this is in stdlib.h. */
char *ptsname(int terminal);

#ifdef __cplusplus
}
#endif
