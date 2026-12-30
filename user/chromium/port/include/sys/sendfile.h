#pragma once
#include <errno.h>
#include <sys/types.h>
static inline ssize_t sendfile(int to, int from, off_t *offset, size_t count) {
    (void)to, (void)from, (void)offset, (void)count;
    errno = ENOSYS;
    return -1;
}
