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

/* The CPUs that a thread may use. Programs can't choose them, and see only one, as with
 * `sysconf`. */
typedef struct {
    unsigned long bits[16];
} cpu_set_t;

int sched_getaffinity(pid_t thread, size_t size, cpu_set_t *result);

#define CPU_SETSIZE 1024
#define CPU_ZERO(set) __builtin_memset((set), 0, sizeof(cpu_set_t))
#define CPU_SET(cpu, set) ((void)((set)->bits[(cpu) / 64] |= 1UL << (cpu) % 64))
#define CPU_CLR(cpu, set) ((void)((set)->bits[(cpu) / 64] &= ~(1UL << (cpu) % 64)))
#define CPU_ISSET(cpu, set) ((int)((set)->bits[(cpu) / 64] >> (cpu) % 64 & 1))
#define CPU_COUNT(set) __minux_cpu_count(set)

static inline int __minux_cpu_count(const cpu_set_t *set)
{
    int count = 0;
    for (int i = 0; i < 16; i++)
        count += __builtin_popcountl(set->bits[i]);
    return count;
}

#ifdef __cplusplus
}
#endif
