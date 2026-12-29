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
int unlink(const char *path);
int rmdir(const char *path);
int ftruncate(int file, off_t size);
int fsync(int file);

int getpid(void);
int getppid(void);
int getpagesize(void);
_Noreturn void _exit(int code);
