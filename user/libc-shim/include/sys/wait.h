/* Part of Minux's C library. */
#pragma once

#include <signal.h>

#include <sys/types.h>

#define WNOHANG 1
#define WUNTRACED 2

#define WIFEXITED(status) (((status) & 0x7f) == 0)
#define WEXITSTATUS(status) ((status) >> 8 & 0xff)
#define WIFSIGNALED(status) (((status) & 0x7f) != 0)
#define WTERMSIG(status) ((status) & 0x7f)

/* There are never any children. */
pid_t wait(int *status);
pid_t waitpid(pid_t which, int *status, int options);
