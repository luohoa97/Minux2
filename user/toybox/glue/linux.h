/* Comes before every file of toybox, and has what it expects from the headers of Linux
   that Minux's C library doesn't have. */
#pragma once

#include <locale.h>
#include <stddef.h>
#include <sys/socket.h>
#include <sys/types.h>

#define ELOOP 40
#define LC_CTYPE_MASK 1
#define NSIG 65
#define SIGSTOP 19
#define SIGTSTP 20
#define SIGTTIN 21
#define SIGTTOU 22
#define SIGURG 23
#define SIGXCPU 24
#define SIGXFSZ 25
#define SIGVTALRM 26
#define SIGPROF 27
#define SIGWINCH 28
#define SIGIO 29
#define SIGSYS 31
#define TIOCNOTTY 0x5422
#define _IOFBF 0
#define _IOLBF 1
#define _IONBF 2
#define _PC_NAME_MAX 3
#define _SC_ARG_MAX 0

/* `syscall` knows neither. */
#define SYS_renameat2 316
#define BLKGETSIZE64 0x80081272
#define IN_MODIFY 2

#define F_SETLK 6
#define F_WRLCK 1
struct flock {
    short l_type, l_whence;
    off_t l_start, l_len;
    pid_t l_pid;
};

long pathconf(const char *path, int what);
long sysconf(int what);
locale_t uselocale(locale_t locale);
long long atoll(const char *text);
uid_t geteuid(void);

/* The commands here never call these, so they don't exist. The code that would is left
   out of the program, but it still has to compile. */
long syscall(long number, ...);
int getentropy(void *to, size_t size);
int lchown(const char *path, uid_t user, gid_t group);
int setuid(uid_t user);
int setgid(gid_t group);
int chroot(const char *path);
int initgroups(const char *user, gid_t group);
pid_t vfork(void);
int execv(const char *path, char *const arguments[]);
ssize_t sendto(int socket, const void *from, size_t length, int flags,
               const struct sockaddr *to, socklen_t size);
ssize_t recvfrom(int socket, void *to, size_t length, int flags, struct sockaddr *from,
                 socklen_t *size);
