/* The settings of the C library's own DNS code. Minux has none of that: the network
 * service looks up names, and getaddrinfo asks it. So res_ninit always fails. */
#pragma once
#include <arpa/nameser.h>
#include <netinet/in.h>
#define MAXNS 3
#define MAXDNSRCH 6
#define MAXRESOLVSORT 10
#define RES_INIT 0x1
#define RES_USEVC 0x8
#define RES_IGNTC 0x20
#define RES_RECURSE 0x40
#define RES_DEFNAMES 0x80
#define RES_DNSRCH 0x200
#define RES_ROTATE 0x4000
#define RES_DEFAULT (RES_RECURSE | RES_DEFNAMES | RES_DNSRCH)
#define _PATH_RESCONF "/etc/resolv.conf"
typedef struct __res_state {
    int retrans, retry;
    unsigned long options;
    int nscount;
    struct sockaddr_in nsaddr_list[MAXNS];
    unsigned short id;
    char *dnsrch[MAXDNSRCH + 1];
    char defdname[256];
    unsigned int ndots : 4;
    unsigned int nsort : 4;
    union {
        struct {
            uint16_t nscount, nsmap[MAXNS];
            int nssocks[MAXNS];
            uint16_t nscount6, nsinit;
            struct sockaddr_in6 *nsaddrs[MAXNS];
        } _ext;
    } _u;
} *res_state;
static inline int res_ninit(res_state state) {
    (void)state;
    return -1;
}
static inline void res_nclose(res_state state) { (void)state; }
static inline int res_init(void) { return -1; }
