/* Numbers of options that the C library refuses. */
#pragma once
#include_next <sys/socket.h>
#define SCM_CREDENTIALS 2
#define SCM_TIMESTAMP 29
#define AF_NETLINK 16
#define PF_NETLINK AF_NETLINK
#define AF_PACKET 17
#define AF_VSOCK 40
#define SOCK_RAW 3
#define SOL_NETLINK 270
#define SO_DEBUG 1
#define SO_TYPE 3
#define SO_DONTROUTE 5
#define SO_BROADCAST 6
#define SO_SNDBUF 7
#define SO_RCVBUF 8
#define SO_PRIORITY 12
#define SO_LINGER 13
#define SO_REUSEPORT 15
#define SO_PASSCRED 16
#define SO_BINDTODEVICE 25
#define SO_TIMESTAMP 29
#define SO_PEERSEC 31
#define SO_MARK 36
#define SO_PROTOCOL 38
#define SO_DOMAIN 39
#define SO_RXQ_OVFL 40
#define SO_TIMESTAMPNS 35
#define SO_TIMESTAMPING 37
#define SO_MAX_PACING_RATE 47
#define SO_TXTIME 61
#define SCM_TXTIME SO_TXTIME
#define MSG_OOB 1
#define MSG_DONTROUTE 4
#define MSG_EOR 0x80
#define MSG_WAITALL 0x100
#define MSG_ERRQUEUE 0x2000
#define MSG_MORE 0x8000
#define MSG_ZEROCOPY 0x4000000
#define MSG_FASTOPEN 0x20000000
struct linger {
    int l_onoff, l_linger;
};
#define MSG_CONFIRM 0x800
#include <errno.h>
struct mmsghdr {
    struct msghdr msg_hdr;
    unsigned int msg_len;
};
#define MSG_WAITFORONE 0x10000
static inline int sendmmsg(int socket, struct mmsghdr *all, unsigned int count, int flags) {
    (void)socket, (void)all, (void)count, (void)flags;
    errno = ENOSYS;
    return -1;
}
struct timespec;
static inline int recvmmsg(int socket, struct mmsghdr *all, unsigned int count, int flags,
                           struct timespec *timeout) {
    (void)socket, (void)all, (void)count, (void)flags, (void)timeout;
    errno = ENOSYS;
    return -1;
}
