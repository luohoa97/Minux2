/* Part of Minux's C library. */
#pragma once

#include <signal.h>
#include <stdint.h>
#include <fcntl.h>

#ifdef __cplusplus
extern "C" {
#endif

#define SFD_NONBLOCK O_NONBLOCK
#define SFD_CLOEXEC O_CLOEXEC

struct signalfd_siginfo {
    uint32_t ssi_signo;
    uint32_t minux_unused[31];
};

/* There are no signals, so nothing ever arrives. */
int signalfd(int file, const sigset_t *signals, int flags);

#ifdef __cplusplus
}
#endif
