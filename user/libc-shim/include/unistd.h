/* Part of Minux's C library. */
#pragma once

#include <stddef.h>
#include <sys/types.h>

#define STDIN_FILENO 0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2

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

int getpid(void);
int getppid(void);
uid_t getuid(void);
int seteuid(uid_t user);
char *ttyname(int file);
int getpagesize(void);
int pipe(int ends[2]);
int pipe2(int ends[2], int flags);

/* These always fail. */
pid_t fork(void);
int execve(const char *path, char *const arguments[], char *const environment[]);
int execvp(const char *name, char *const arguments[]);
int execl(const char *path, const char *argument, ...);
pid_t setsid(void);
_Noreturn void _exit(int code);

/* Up to 256 random bytes that nobody can guess. Fails if the CPU can't make any. */
int getentropy(void *to, size_t size);
