/* Comes before every file of procps, and has what it expects from the headers of Linux that
   Minux's C library doesn't have. */
#pragma once

#include "config.h"

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <sys/types.h>

/* Every directory can be opened just for what is in it. */
#ifndef O_PATH
#define O_PATH 0
#endif

/* `pkill -q` hands the other program a number with the signal. Nothing here can do that, so
   it says so. */
union sigval {
    int sival_int;
    void *sival_ptr;
};
struct signal_with_value {
    int si_signo, si_errno, si_code;
    pid_t si_pid;
    uid_t si_uid;
    union sigval si_value;
};
#define siginfo_t struct signal_with_value
static inline int sigqueue(pid_t process, int signal, const union sigval value) {
    errno = ENOSYS;
    return -1;
}
long syscall(long number, ...);

/* Only for their names, because nothing can send these. */
#define SIGRTMIN 35
#define SIGRTMAX 64
