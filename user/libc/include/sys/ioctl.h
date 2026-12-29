/* Part of Minux's C library. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

/* A request's number says how large its argument is, and who writes to it. */
#define _IOC(who, type, number, size) ((who) << 30 | (size) << 16 | (type) << 8 | (number))
#define _IOC_NONE 0u
#define _IOC_WRITE 1u
#define _IOC_READ 2u
#define _IOC_DIR(request) ((request) >> 30 & 3)
#define _IOC_SIZE(request) ((request) >> 16 & 0x3fff)
#define _IOC_TYPE(request) ((request) >> 8 & 0xff)
#define _IOC_NR(request) ((request) & 0xff)
#define _IO(type, number) _IOC(0u, type, number, 0)
#define _IOW(type, number, argument) _IOC(1u, type, number, sizeof(argument))
#define _IOR(type, number, argument) _IOC(2u, type, number, sizeof(argument))
#define _IOWR(type, number, argument) _IOC(3u, type, number, sizeof(argument))

#define TIOCGPGRP 0x540f
#define TIOCSPGRP 0x5410
#define TIOCGWINSZ 0x5413
#define TIOCSWINSZ 0x5414
/* How many bytes can be read right away, for a pipe. */
#define FIONREAD 0x541b

/* For programs that list the network's interfaces. Only the network service knows them here,
   so asking for one fails. */
#define SIOCGIFCONF 0x8912
#define SIOCGIFFLAGS 0x8913
#define SIOCGIFADDR 0x8915
#define SIOCGIFBRDADDR 0x8919
#define SIOCGIFNETMASK 0x891b

struct winsize {
    unsigned short ws_row, ws_col, ws_xpixel, ws_ypixel;
};

/* Only knows the requests above that aren't for the network. All but the last are for a
   terminal, and the one to change the size is for files from forkpty. */
int ioctl(int file, unsigned long request, ...);

#ifdef __cplusplus
}
#endif
