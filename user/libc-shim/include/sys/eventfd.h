/* Part of Minux's C library. */
#pragma once

#include <stdint.h>
#include <fcntl.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define EFD_SEMAPHORE 1
#define EFD_NONBLOCK O_NONBLOCK
#define EFD_CLOEXEC O_CLOEXEC

int eventfd(unsigned count, int flags);

typedef uint64_t eventfd_t;
int eventfd_read(int file, eventfd_t *value);
int eventfd_write(int file, eventfd_t value);

#ifdef __cplusplus
}
#endif
