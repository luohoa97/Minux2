/* A program can't look into another one here. */
#pragma once
#include <errno.h>
#include <sys/types.h>
#include <linux/ptrace.h>
enum { PTRACE_MINUX_NOTHING = -1 };
static inline long ptrace(int request, ...) {
    (void)request;
    errno = ENOSYS;
    return -1;
}
