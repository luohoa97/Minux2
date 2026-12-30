/* What Linux has and Minux has not. */
#pragma once
#include_next <poll.h>
#ifndef POLLRDHUP
#define POLLRDHUP 0x2000
#endif
