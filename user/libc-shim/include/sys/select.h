/* Part of Minux's C library. */
#pragma once

#include <bits/sigset.h>
#include <bits/times.h>
#include <string.h>

#ifdef __cplusplus
extern "C" {
#endif

#define FD_SETSIZE 1024

typedef struct {
    unsigned long __bits[FD_SETSIZE / 64];
} fd_set;

#define FD_ZERO(set) memset(set, 0, sizeof(fd_set))
#define FD_SET(file, set) ((void)((set)->__bits[(file) / 64] |= 1ul << (file) % 64))
#define FD_CLR(file, set) ((void)((set)->__bits[(file) / 64] &= ~(1ul << (file) % 64)))
#define FD_ISSET(file, set) (((set)->__bits[(file) / 64] >> (file) % 64 & 1) != 0)

int select(int count, fd_set *reads, fd_set *writes, fd_set *errors, struct timeval *limit);
int pselect(int count, fd_set *reads, fd_set *writes, fd_set *errors,
            const struct timespec *limit, const sigset_t *mask);

#ifdef __cplusplus
}
#endif
