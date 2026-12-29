/* Part of Minux's C library. */
#pragma once

#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct { unsigned all[8]; } sem_t;

/* Only for the threads of one program. */
int sem_init(sem_t *semaphore, int shared, unsigned count);
int sem_destroy(sem_t *semaphore);
int sem_post(sem_t *semaphore);
int sem_getvalue(sem_t *semaphore, int *count);
int sem_wait(sem_t *semaphore);
int sem_trywait(sem_t *semaphore);
int sem_timedwait(sem_t *semaphore, const struct timespec *end);

#ifdef __cplusplus
}
#endif
