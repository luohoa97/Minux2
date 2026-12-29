/* Part of Minux's C library. Only for IPv4. */
#pragma once

#include <netinet/in.h>

int inet_aton(const char *text, struct in_addr *result);
int inet_pton(int family, const char *text, void *result);
const char *inet_ntop(int family, const void *address, char *to, socklen_t room);
