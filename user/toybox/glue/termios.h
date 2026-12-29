/* For toybox. Minux has none of this, so everything here fails. */
#pragma once

#include <sys/ioctl.h>

typedef unsigned tcflag_t;
typedef unsigned speed_t;

struct termios {
    tcflag_t c_iflag, c_oflag, c_cflag, c_lflag;
    unsigned char c_line, c_cc[32];
    speed_t c_ispeed, c_ospeed;
};

#define TCSANOW 0
#define TCSAFLUSH 2
#define TCIFLUSH 0
#define OPOST 1
#define ONLCR 4
#define ISIG 1
#define ICANON 2
#define ECHO 8
#define ECHOE 16
#define ECHOK 32
#define ECHOCTL 512
#define ECHOKE 2048
#define IEXTEN 32768
#define ICRNL 256
#define IXANY 2048
#define IXON 1024
#define IXOFF 4096
#define IUTF8 16384
#define CS8 48
#define CREAD 128
#define CBAUD 4111

int tcgetattr(int file, struct termios *result);
int tcsetattr(int file, int when, const struct termios *settings);
int tcflush(int file, int what);
void cfmakeraw(struct termios *settings);
int cfsetspeed(struct termios *settings, speed_t speed);
