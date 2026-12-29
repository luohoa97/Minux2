/* Part of Minux's C library. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

int sched_yield(void);
/* Programs can't find that out, so this fails. */
int sched_getcpu(void);

#ifdef __cplusplus
}
#endif
