#pragma once
#include_next <sys/epoll.h>
#define EPOLLRDHUP 0x2000
#define EPOLLPRI 2
#define EPOLLWAKEUP (1u << 29)
#define EPOLLEXCLUSIVE (1u << 28)
