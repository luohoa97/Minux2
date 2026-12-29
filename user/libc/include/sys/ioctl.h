/* Part of Minux's C library. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

/* A request's number says how large its argument is, and who writes to it. */
#define _IOC(who, type, number, size) ((who) << 30 | (size) << 16 | (type) << 8 | (number))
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

struct winsize {
    unsigned short ws_row, ws_col, ws_xpixel, ws_ypixel;
};

/* Only knows the requests above. All but the last are for a terminal, and the one to change
   the size is for files from forkpty. */
int ioctl(int file, unsigned long request, ...);

#ifdef __cplusplus
}
#endif
