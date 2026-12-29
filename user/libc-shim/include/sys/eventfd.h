/* Part of Minux's C library. */
#pragma once

#include <stdint.h>
#include <fcntl.h>

#define EFD_SEMAPHORE 1
#define EFD_NONBLOCK O_NONBLOCK
#define EFD_CLOEXEC O_CLOEXEC

int eventfd(unsigned count, int flags);
