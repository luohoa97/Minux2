/* Names and numbers of network cards, of which programs see none. */
#pragma once
#include <errno.h>
#include <sys/socket.h>
#include <sys/types.h>
#ifndef _LINUX_IF_H
#define IFNAMSIZ 16
#define IFF_UP 0x1
#define IFF_BROADCAST 0x2
#define IFF_LOOPBACK 0x8
#define IFF_POINTOPOINT 0x10
#define IFF_RUNNING 0x40
#define IFF_PROMISC 0x100
#define IFF_MULTICAST 0x1000
#endif
#define IF_NAMESIZE 16
struct if_nameindex {
    unsigned int if_index;
    char *if_name;
};
static inline unsigned int if_nametoindex(const char *name) {
    (void)name;
    errno = ENODEV;
    return 0;
}
static inline char *if_indextoname(unsigned int number, char *name) {
    (void)number;
    (void)name;
    errno = ENXIO;
    return 0;
}
