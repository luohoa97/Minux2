/* Part of Minux's C library. */
#pragma once

#include <sys/types.h>
#include <sys/uio.h>
#include <fcntl.h>

#ifdef __cplusplus
extern "C" {
#endif

#define AF_UNSPEC 0
#define PF_UNSPEC AF_UNSPEC
#define AF_UNIX 1
#define AF_LOCAL AF_UNIX
#define PF_UNIX AF_UNIX
#define PF_LOCAL AF_UNIX
#define AF_INET 2
#define PF_INET AF_INET
/* Only so that programs can say that they don't want it. */
#define AF_INET6 10
#define PF_INET6 AF_INET6

#define SOCK_STREAM 1
#define SOCK_DGRAM 2
/* Sockets for this fail. */
#define SOCK_SEQPACKET 5
#define SOMAXCONN 4096
#define SOCK_NONBLOCK O_NONBLOCK
#define SOCK_CLOEXEC O_CLOEXEC

#define SOL_SOCKET 1
#define SO_REUSEADDR 2
#define SO_TYPE 3
#define SO_ERROR 4
#define SO_BROADCAST 6
#define SO_SNDBUF 7
#define SO_RCVBUF 8
#define SO_KEEPALIVE 9
#define SO_OOBINLINE 10
#define SO_PEERCRED 17
#define SO_RCVTIMEO 20
#define SO_SNDTIMEO 21
#define SO_ACCEPTCONN 30
#define SCM_RIGHTS 1

#define MSG_PEEK 2
#define MSG_TRUNC 0x20
#define MSG_CTRUNC 8
#define MSG_TRUNC 0x20
#define MSG_DONTWAIT 0x40
#define MSG_EOR 0x80
#define MSG_NOSIGNAL 0x4000
#define MSG_CMSG_CLOEXEC 0x40000000

/* The most connections that wait to be accepted. */
#define SOMAXCONN 128

#define SHUT_RD 0
#define SHUT_WR 1
#define SHUT_RDWR 2

typedef unsigned socklen_t;
typedef unsigned short sa_family_t;

struct sockaddr {
    sa_family_t sa_family;
    char sa_data[14];
};

/* Has room for any address. */
struct sockaddr_storage {
    sa_family_t ss_family;
    char __room[128 - sizeof(sa_family_t) - sizeof(long)];
    long __align;
};

struct ucred {
    pid_t pid;
    uid_t uid;
    gid_t gid;
};

struct msghdr {
    void *msg_name;
    socklen_t msg_namelen;
    struct iovec *msg_iov;
    size_t msg_iovlen;
    void *msg_control;
    size_t msg_controllen;
    int msg_flags;
};

struct cmsghdr {
    size_t cmsg_len;
    int cmsg_level;
    int cmsg_type;
};

#define CMSG_ALIGN(size) (((size) + sizeof(size_t) - 1) & ~(sizeof(size_t) - 1))
#define CMSG_DATA(control) ((unsigned char *)((struct cmsghdr *)(control) + 1))
#define CMSG_LEN(size) (sizeof(struct cmsghdr) + (size))
#define CMSG_SPACE(size) (sizeof(struct cmsghdr) + CMSG_ALIGN(size))
#define CMSG_FIRSTHDR(message) \
    ((message)->msg_controllen >= sizeof(struct cmsghdr) \
         ? (struct cmsghdr *)(message)->msg_control \
         : (struct cmsghdr *)0)
#define CMSG_NXTHDR(message, control) \
    ((char *)(control) + CMSG_ALIGN((control)->cmsg_len) + sizeof(struct cmsghdr) \
             > (char *)(message)->msg_control + (message)->msg_controllen \
         ? (struct cmsghdr *)0 \
         : (struct cmsghdr *)((char *)(control) + CMSG_ALIGN((control)->cmsg_len)))

int socketpair(int family, int kind, int protocol, int result[2]);
int socket(int family, int kind, int protocol);
int bind(int socket, const struct sockaddr *address, socklen_t length);
int listen(int socket, int waiting);
int accept(int socket, struct sockaddr *address, socklen_t *length);
int connect(int socket, const struct sockaddr *address, socklen_t length);
int shutdown(int socket, int how);
int getsockname(int socket, struct sockaddr *address, socklen_t *length);
int getpeername(int socket, struct sockaddr *address, socklen_t *length);
ssize_t send(int socket, const void *from, size_t length, int flags);
ssize_t recv(int socket, void *to, size_t length, int flags);
/* Sockets here are always connected to one place, so the address makes no difference. */
ssize_t sendto(int socket, const void *from, size_t length, int flags,
               const struct sockaddr *address, socklen_t address_length);
ssize_t recvfrom(int socket, void *to, size_t length, int flags, struct sockaddr *address,
                 socklen_t *address_length);
ssize_t sendmsg(int socket, const struct msghdr *message, int flags);
ssize_t recvmsg(int socket, struct msghdr *message, int flags);
int getsockopt(int socket, int level, int option, void *result, socklen_t *length);
int setsockopt(int socket, int level, int option, const void *value, socklen_t length);

#ifdef __cplusplus
}
#endif
