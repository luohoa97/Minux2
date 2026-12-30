/* Part of Minux's C library. */
#pragma once

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

#define SCHED_OTHER 0
#define SCHED_FIFO 1
#define SCHED_RR 2
#define SCHED_BATCH 3
#define SCHED_IDLE 5

struct sched_param {
    int sched_priority;
};

int sched_yield(void);
/* Threads have no priorities: all are SCHED_OTHER with priority 0, which is also all that
 * can be set. */
int sched_get_priority_min(int kind);
int sched_get_priority_max(int kind);
int sched_getscheduler(pid_t thread);
int sched_getparam(pid_t thread, struct sched_param *result);
int sched_setscheduler(pid_t thread, int kind, const struct sched_param *priority);
/* Programs can't find that out, so this fails. */
int sched_getcpu(void);

#ifdef __cplusplus
}
#endif
