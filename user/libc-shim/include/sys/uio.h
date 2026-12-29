/* Part of Minux's C library. */
#pragma once

#include <sys/types.h>

struct iovec {
    void *iov_base;
    size_t iov_len;
};

ssize_t writev(int file, const struct iovec *pieces, int count);
