/* Part of Minux's C library. */
#pragma once

/* A request's number says how large its argument is, and who writes to it. */
#define _IOC(who, type, number, size) ((who) << 30 | (size) << 16 | (type) << 8 | (number))
#define _IO(type, number) _IOC(0u, type, number, 0)
#define _IOW(type, number, argument) _IOC(1u, type, number, sizeof(argument))
#define _IOR(type, number, argument) _IOC(2u, type, number, sizeof(argument))
#define _IOWR(type, number, argument) _IOC(3u, type, number, sizeof(argument))

/* Always fails. */
int ioctl(int file, unsigned long request, ...);
