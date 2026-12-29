/* Part of Minux's C library. */
#pragma once

#include <bits/times.h>
#include <sys/types.h>
#include <time.h>

int gettimeofday(struct timeval *now, void *zone);
