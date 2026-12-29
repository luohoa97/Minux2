#pragma once
#include <sys/types.h>
#include <unistd.h>
// It never has to wait, so these make no difference.
#define GRND_NONBLOCK 1
#define GRND_RANDOM 2
ssize_t getrandom(void *to, size_t size, unsigned flags);
