/* Part of Minux's C library. */
#pragma once

#include <fcntl.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

/* A file for a program that this one started. It can be read once that program ended, for
 * <poll.h> and the like. `waitid` with P_PIDFD then says how. */
#define PIDFD_NONBLOCK O_NONBLOCK

int pidfd_open(pid_t process, unsigned flags);

#ifdef __cplusplus
}
#endif
