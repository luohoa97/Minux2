/* The locks that musl's files use inside. */
#pragma once

#include <pthread.h>

#define LOCK(lock) pthread_spin_lock((pthread_spinlock_t *)(lock))
#define UNLOCK(lock) pthread_spin_unlock((pthread_spinlock_t *)(lock))
