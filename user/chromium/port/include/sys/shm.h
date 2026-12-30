/* Shared memory by number, which Minux doesn't have. */
#pragma once
#include <errno.h>
#include <stddef.h>
#include <sys/ipc.h>
#define SHM_RDONLY 010000
struct shmid_ds {
    size_t shm_segsz;
    unsigned long shm_nattch;
};
static inline int shmget(key_t key, size_t size, int flags) {
    (void)key, (void)size, (void)flags;
    errno = ENOSYS;
    return -1;
}
static inline void *shmat(int id, const void *where, int flags) {
    (void)id, (void)where, (void)flags;
    errno = ENOSYS;
    return (void *)-1;
}
static inline int shmdt(const void *where) {
    (void)where;
    errno = ENOSYS;
    return -1;
}
static inline int shmctl(int id, int what, struct shmid_ds *about) {
    (void)id, (void)what, (void)about;
    errno = ENOSYS;
    return -1;
}
