/* Part of Minux's C library. */
#pragma once

#include <fcntl.h>
#include <stddef.h>
#include <sys/stat.h>

#ifdef __cplusplus
extern "C" {
#endif

struct utimbuf {
    time_t actime, modtime;
};

static inline int utime(const char *path, const struct utimbuf *times) {
    struct timespec both[2];

    if (times) {
        both[0] = (struct timespec){times->actime, 0};
        both[1] = (struct timespec){times->modtime, 0};
    }
    return utimensat(AT_FDCWD, path, times ? both : NULL, 0);
}

#ifdef __cplusplus
}
#endif
