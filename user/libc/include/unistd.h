/* Part of Minux's C library. */
#pragma once

#include <features.h>
#include <stddef.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

#define STDIN_FILENO 0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2

#define _SC_ARG_MAX 0
#define _SC_CLK_TCK 2
#define _SC_OPEN_MAX 4
#define _SC_PAGESIZE 30
#define _SC_PAGE_SIZE 30
#define _SC_GETPW_R_SIZE_MAX 70
#define _SC_NPROCESSORS_CONF 83
#define _SC_NPROCESSORS_ONLN 84
#define _SC_PHYS_PAGES 85
#define _SC_AVPHYS_PAGES 86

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
int gettid(void);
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

unsigned sleep(unsigned seconds);
int usleep(useconds_t microseconds);
/* The next signal never comes. */
unsigned alarm(unsigned seconds);
int dup3(int file, int number, int flags);
int truncate(const char *path, off_t size);
int fdatasync(int file);
void sync(void);
int chown(const char *path, uid_t user, gid_t group);
int lchown(const char *path, uid_t user, gid_t group);
int execlp(const char *name, const char *argument, ...);
int execle(const char *path, const char *argument, ...);
int nice(int step);
pid_t getsid(pid_t process);
int setreuid(uid_t real, uid_t effective);
int setregid(gid_t real, gid_t effective);
int getgroups(int count, gid_t *groups);
char *getlogin(void);
int getlogin_r(char *to, size_t size);
int getdtablesize(void);
long pathconf(const char *path, int name);
long fpathconf(int file, int name);
size_t confstr(int name, char *to, size_t size);
char *get_current_dir_name(void);
void swab(const void *__restrict from, void *__restrict to, ssize_t size);
extern char **environ;

#define _PC_LINK_MAX 0
#define _PC_MAX_CANON 1
#define _PC_MAX_INPUT 2
#define _PC_NAME_MAX 3
#define _PC_PATH_MAX 4
#define _PC_PIPE_BUF 5
#define _PC_CHOWN_RESTRICTED 6
#define _PC_NO_TRUNC 7
#define _PC_VDISABLE 8

#define _POSIX_VERSION 200809L
#define _POSIX_THREADS _POSIX_VERSION
/* A thread's stack can have a size: pthread_attr_setstacksize */
#define _POSIX_THREAD_ATTR_STACKSIZE _POSIX_VERSION
#define _POSIX_MAPPED_FILES _POSIX_VERSION
#define _POSIX_MONOTONIC_CLOCK _POSIX_VERSION

#ifdef __cplusplus
}
#endif
