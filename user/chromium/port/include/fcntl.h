/* What Linux has and Minux has not. */
#pragma once
#include_next <fcntl.h>
#include <errno.h>
#include <sys/types.h>
#define O_ASYNC 020000
#define O_DIRECT 040000
#define O_NOATIME 01000000
#define O_PATH 010000000
#define O_NDELAY O_NONBLOCK
#define O_TMPFILE 020200000
#define F_SETOWN 8
#define F_SETSIG 10
#define F_OFD_GETLK 36
#define F_OFD_SETLK 37
#define F_OFD_SETLKW 38
#define F_SETLEASE 1024
#define F_GETLEASE 1025
#define F_NOTIFY 1026
#define F_SETPIPE_SZ 1031
#define F_GETPIPE_SZ 1032
#define F_SEAL_FUTURE_WRITE 0x10
#define AT_NO_AUTOMOUNT 0x800
#define FALLOC_FL_KEEP_SIZE 1
#define FALLOC_FL_PUNCH_HOLE 2
#ifdef __cplusplus
extern "C" {
#endif
/* Files grow as they are written. */
static inline int fallocate(int file, int how, off_t start, off_t length) {
  (void)file, (void)how, (void)start, (void)length;
  errno = EOPNOTSUPP;
  return -1;
}
#ifdef __cplusplus
}
#endif
