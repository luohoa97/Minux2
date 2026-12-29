/* Part of Minux's C library. */
#pragma once

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

struct iovec {
    void *iov_base;
    size_t iov_len;
};

ssize_t writev(int file, const struct iovec *pieces, int count);
ssize_t readv(int file, const struct iovec *pieces, int count);

#ifdef __cplusplus
}
#endif
