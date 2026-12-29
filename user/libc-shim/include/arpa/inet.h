/* Part of Minux's C library. Only for IPv4. */
#pragma once

#include <netinet/in.h>

#ifdef __cplusplus
extern "C" {
#endif

int inet_aton(const char *text, struct in_addr *result);
int inet_pton(int family, const char *text, void *result);
const char *inet_ntop(int family, const void *address, char *to, socklen_t room);
in_addr_t inet_addr(const char *text);
char *inet_ntoa(struct in_addr address);

#ifdef __cplusplus
}
#endif
