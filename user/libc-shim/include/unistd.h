/* Part of Minux's C library. */
#pragma once

#include <stddef.h>
#include <sys/types.h>

#define STDIN_FILENO 0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2

#define _SC_ARG_MAX 0
#define _SC_CLK_TCK 2
#define _SC_OPEN_MAX 4
#define _SC_PAGESIZE 30
#define _SC_NPROCESSORS_ONLN 84

#define F_OK 0
#define X_OK 1
#define W_OK 2
#define R_OK 4

#ifndef SEEK_SET
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
#endif

ssize_t read(int file, void *to, size_t size);
ssize_t pread(int file, void *to, size_t size, off_t offset);
ssize_t write(int file, const void *from, size_t size);
ssize_t pwrite(int file, const void *from, size_t size, off_t offset);
off_t lseek(int file, off_t offset, int from);
int close(int file);
int dup(int file);
int isatty(int file);
int access(const char *path, int mode);
int eaccess(const char *path, int mode);
int faccessat(int directory, const char *path, int mode, int flags);
int dup2(int file, int number);
int chdir(const char *path);
int fchdir(int file);
char *getcwd(char *to, size_t size);
int unlinkat(int directory, const char *path, int flags);
/* There are no links or owners, so these always fail. */
ssize_t readlink(const char *path, char *to, size_t size);
ssize_t readlinkat(int directory, const char *path, char *to, size_t size);
int symlink(const char *to, const char *path);
int symlinkat(const char *to, int directory, const char *path);
int link(const char *from, const char *path);
int linkat(int from_directory, const char *from, int directory, const char *path, int flags);
int fchown(int file, uid_t user, gid_t group);
int fchownat(int directory, const char *path, uid_t user, gid_t group, int flags);

int unlink(const char *path);
int rmdir(const char *path);
int ftruncate(int file, off_t size);
int fsync(int file);

/* Every program is number 1 for itself, and its own children count from 2. */
int getpid(void);
int getppid(void);
pid_t getpgrp(void);
pid_t getpgid(pid_t process);
int setpgid(pid_t process, pid_t group);
pid_t tcgetpgrp(int file);
int tcsetpgrp(int file, pid_t group);
/* There is one user, with a number that gives no rights. */
uid_t getuid(void);
uid_t geteuid(void);
gid_t getgid(void);
gid_t getegid(void);
int setuid(uid_t user);
int seteuid(uid_t user);
int setgid(gid_t group);
int setegid(gid_t group);
char *ttyname(int file);
int pause(void);
int ttyname_r(int file, char *to, size_t size);
char *ctermid(char *to);
int gethostname(char *to, size_t size);
long sysconf(int name);
int getpagesize(void);
int pipe(int ends[2]);
int pipe2(int ends[2], int flags);

/* Goes on as the child, until that calls execve or _exit. See src/vfork.rs. */
pid_t vfork(void) __attribute__((returns_twice));
/* Like the functions in <spawn.h>, only for a program that has memory for others. This one
 * stays until the other ends, and ends with it. */
int execve(const char *path, char *const arguments[], char *const environment[]);
int execv(const char *path, char *const arguments[]);
int execvp(const char *name, char *const arguments[]);

/* These always fail. */
pid_t fork(void);
int execl(const char *path, const char *argument, ...);
pid_t setsid(void);
_Noreturn void _exit(int code);

/* Up to 256 random bytes that nobody can guess. Fails if the CPU can't make any. */
int getentropy(void *to, size_t size);

extern char *optarg;
extern int optind, opterr, optopt;
int getopt(int count, char *const *arguments, const char *options);
