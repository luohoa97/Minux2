/* Part of Minux's C library. */
#pragma once

#include <sys/types.h>

#define PROT_NONE 0
#define PROT_READ 1
#define PROT_WRITE 2
#define PROT_EXEC 4

#define MAP_SHARED 1
#define MAP_PRIVATE 2
#define MAP_FIXED 0x10
#define MAP_ANONYMOUS 0x20
#define MAP_ANON MAP_ANONYMOUS
#define MAP_FAILED ((void *)-1)

/* A mapped file is a copy. */
void *mmap(void *hint, size_t size, int protection, int flags, int file, off_t offset);
int munmap(void *start, size_t size);
int mprotect(void *start, size_t size, int protection);
