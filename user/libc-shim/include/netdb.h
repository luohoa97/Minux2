/* Part of Minux's C library. */
#pragma once

#include <netinet/in.h>

#ifdef __cplusplus
extern "C" {
#endif

#define AI_PASSIVE 1
#define AI_NUMERICHOST 4
#define AI_V4MAPPED 8
#define AI_ALL 0x10
#define AI_ADDRCONFIG 0x20
#define AI_NUMERICSERV 0x400

#define EAI_BADFLAGS -1
#define EAI_NONAME -2
#define EAI_AGAIN -3
#define EAI_FAMILY -6
#define EAI_SOCKTYPE -7
#define EAI_SERVICE -8
#define EAI_MEMORY -10

struct addrinfo {
    int ai_flags;
    int ai_family;
    int ai_socktype;
    int ai_protocol;
    socklen_t ai_addrlen;
    struct sockaddr *ai_addr;
    char *ai_canonname;
    struct addrinfo *ai_next;
};

int getaddrinfo(const char *name, const char *port, const struct addrinfo *hints,
                struct addrinfo **result);
void freeaddrinfo(struct addrinfo *info);
const char *gai_strerror(int code);

#define NI_NUMERICHOST 1
#define NI_NUMERICSERV 2
#define NI_NAMEREQD 8
#define NI_DGRAM 16
#define NI_MAXHOST 255
#define NI_MAXSERV 32
#define EAI_FAIL -4
#define EAI_SYSTEM -11
#define EAI_OVERFLOW -12
/* Only gives numbers, never names. */
int getnameinfo(const struct sockaddr *address, socklen_t length, char *host, socklen_t host_room,
                char *port, socklen_t port_room, int flags);

struct hostent {
    char *h_name;
    char **h_aliases;
    int h_addrtype;
    int h_length;
    char **h_addr_list;
};
#define h_addr h_addr_list[0]
struct hostent *gethostbyname(const char *name);

struct servent {
    char *s_name;
    char **s_aliases;
    int s_port;
    char *s_proto;
};
/* Nothing lists the names of ports, so these find none. */
struct servent *getservbyname(const char *name, const char *protocol);
struct servent *getservbyport(int port, const char *protocol);

#define HOST_NOT_FOUND 1
#define TRY_AGAIN 2
#define NO_RECOVERY 3
#define NO_DATA 4
extern int h_errno;
const char *hstrerror(int code);
void herror(const char *text);

#ifdef __cplusplus
}
#endif
