#pragma once

typedef unsigned long rlim_t;
struct rlimit {
    rlim_t rlim_cur;
    rlim_t rlim_max;
};

#define RLIM_INFINITY (~0ul)
#define RLIMIT_NOFILE 7

int getrlimit(int what, struct rlimit *limits);
int setrlimit(int what, const struct rlimit *limits);
