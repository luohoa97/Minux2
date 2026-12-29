/* Part of Minux's C library. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

#define LOCK_SH 1
#define LOCK_EX 2
#define LOCK_NB 4
#define LOCK_UN 8

/* Always gets the lock, because no other program sees the same files with it. */
int flock(int file, int operation);

#ifdef __cplusplus
}
#endif
