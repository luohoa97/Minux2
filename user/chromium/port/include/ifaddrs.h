/* The addresses of this computer, which programs don't see. */
#pragma once
#include <errno.h>
#include <sys/socket.h>
struct ifaddrs {
    struct ifaddrs *ifa_next;
    char *ifa_name;
    unsigned int ifa_flags;
    struct sockaddr *ifa_addr, *ifa_netmask;
    union {
        struct sockaddr *ifu_broadaddr, *ifu_dstaddr;
    } ifa_ifu;
    void *ifa_data;
};
#define ifa_broadaddr ifa_ifu.ifu_broadaddr
#define ifa_dstaddr ifa_ifu.ifu_dstaddr
static inline int getifaddrs(struct ifaddrs **result) {
    *result = 0;
    errno = ENOSYS;
    return -1;
}
static inline void freeifaddrs(struct ifaddrs *all) { (void)all; }
