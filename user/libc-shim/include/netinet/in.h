/* Part of Minux's C library. */
#pragma once

#include <endian.h>
#include <stdint.h>
#include <sys/socket.h>

#define IPPROTO_IP 0
#define IPPROTO_TCP 6
/* Sockets for this fail. */
#define IPPROTO_UDP 17

#define INET_ADDRSTRLEN 16
#define INET6_ADDRSTRLEN 46

#define htons(number) htobe16(number)
#define ntohs(number) be16toh(number)
#define htonl(number) htobe32(number)
#define ntohl(number) be32toh(number)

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
    unsigned char s6_addr[16];
};

struct sockaddr_in6 {
    sa_family_t sin6_family;
    in_port_t sin6_port;
    uint32_t sin6_flowinfo;
    struct in6_addr sin6_addr;
    uint32_t sin6_scope_id;
};
