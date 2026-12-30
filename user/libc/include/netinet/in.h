/* Part of Minux's C library. */
#pragma once

#include <endian.h>
#include <stdint.h>
#include <sys/socket.h>

#ifdef __cplusplus
extern "C" {
#endif

#define IPPROTO_IP 0
#define IPPROTO_TCP 6
/* Sockets for this fail. */
#define IPPROTO_UDP 17

#define IPPROTO_IPV6 41

/* Settings of a connection. Nothing here changes how it works. */
#define IP_TOS 1
#define IP_TTL 2
#define IP_MULTICAST_IF 32
#define IP_MULTICAST_TTL 33
#define IP_MULTICAST_LOOP 34
#define IP_ADD_MEMBERSHIP 35
#define IP_DROP_MEMBERSHIP 36
#define IPV6_UNICAST_HOPS 16
#define IPV6_MULTICAST_IF 17
#define IPV6_MULTICAST_HOPS 18
#define IPV6_MULTICAST_LOOP 19
#define IPV6_JOIN_GROUP 20
#define IPV6_LEAVE_GROUP 21
#define IPV6_V6ONLY 26
#define IPV6_RECVPKTINFO 49
#define IPV6_PKTINFO 50
#define IPV6_RECVHOPLIMIT 51
#define IPV6_HOPLIMIT 52
#define IPV6_TCLASS 67

#define INET_ADDRSTRLEN 16
#define INET6_ADDRSTRLEN 46

uint16_t htons(uint16_t number);
uint16_t ntohs(uint16_t number);
uint32_t htonl(uint32_t number);
uint32_t ntohl(uint32_t number);

typedef uint16_t in_port_t;
typedef uint32_t in_addr_t;

struct in_addr {
    in_addr_t s_addr;
};

struct sockaddr_in {
    sa_family_t sin_family;
    in_port_t sin_port;
    struct in_addr sin_addr;
    unsigned char sin_zero[8];
};

/* For programs that also know IPv6. Nothing here does. */
struct in6_addr {
    /* A union as in other C libraries, because programs write three braces. */
    union {
        unsigned char __s6_addr[16];
    } __in6_union;
};
#define s6_addr __in6_union.__s6_addr

struct sockaddr_in6 {
    sa_family_t sin6_family;
    in_port_t sin6_port;
    uint32_t sin6_flowinfo;
    struct in6_addr sin6_addr;
    uint32_t sin6_scope_id;
};

struct ip_mreq {
    struct in_addr imr_multiaddr;
    struct in_addr imr_interface;
};

struct ipv6_mreq {
    struct in6_addr ipv6mr_multiaddr;
    unsigned ipv6mr_interface;
};

struct in6_pktinfo {
    struct in6_addr ipi6_addr;
    unsigned ipi6_ifindex;
};

/* What kind an address is. */
#define IN_MULTICAST(address) (((in_addr_t)(address) & 0xf0000000) == 0xe0000000)
#define __in6_byte(address, n) (((const struct in6_addr *)(address))->s6_addr[n])
#define __in6_word(address, n) (((const uint32_t *)(const void *)(address))[n])
#define IN6_IS_ADDR_UNSPECIFIED(a) \
    (__in6_word(a, 0) == 0 && __in6_word(a, 1) == 0 && __in6_word(a, 2) == 0 && __in6_word(a, 3) == 0)
#define IN6_IS_ADDR_LOOPBACK(a) \
    (__in6_word(a, 0) == 0 && __in6_word(a, 1) == 0 && __in6_word(a, 2) == 0 \
     && __in6_byte(a, 12) == 0 && __in6_byte(a, 13) == 0 && __in6_byte(a, 14) == 0 \
     && __in6_byte(a, 15) == 1)
#define IN6_IS_ADDR_MULTICAST(a) (__in6_byte(a, 0) == 0xff)
#define IN6_IS_ADDR_LINKLOCAL(a) (__in6_byte(a, 0) == 0xfe && (__in6_byte(a, 1) & 0xc0) == 0x80)
#define IN6_IS_ADDR_SITELOCAL(a) (__in6_byte(a, 0) == 0xfe && (__in6_byte(a, 1) & 0xc0) == 0xc0)
#define IN6_IS_ADDR_V4MAPPED(a) \
    (__in6_word(a, 0) == 0 && __in6_word(a, 1) == 0 && __in6_byte(a, 8) == 0 \
     && __in6_byte(a, 9) == 0 && __in6_byte(a, 10) == 0xff && __in6_byte(a, 11) == 0xff)
#define IN6_IS_ADDR_MC_NODELOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && (__in6_byte(a, 1) & 15) == 1)
#define IN6_IS_ADDR_MC_LINKLOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && (__in6_byte(a, 1) & 15) == 2)
#define IN6_IS_ADDR_MC_SITELOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && (__in6_byte(a, 1) & 15) == 5)
#define IN6_IS_ADDR_MC_ORGLOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && (__in6_byte(a, 1) & 15) == 8)
#define IN6_IS_ADDR_MC_GLOBAL(a) (IN6_IS_ADDR_MULTICAST(a) && (__in6_byte(a, 1) & 15) == 14)

#define INADDR_ANY 0u
#define INADDR_LOOPBACK 0x7f000001u
#define INADDR_BROADCAST 0xffffffffu
#define INADDR_NONE 0xffffffffu
#define IN6ADDR_ANY_INIT {{{0}}}
#define IN6ADDR_LOOPBACK_INIT {{{0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1}}}
extern const struct in6_addr in6addr_any, in6addr_loopback;

#ifdef __cplusplus
}
#endif
