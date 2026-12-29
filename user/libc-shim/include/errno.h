/* Part of Minux's C library. */
#pragma once

#include <bits/errno.h>

#ifdef __cplusplus
extern "C" {
#endif

int *__errno_location(void);
#define errno (*__errno_location())

/* What this program was started as. */
extern char *program_invocation_short_name;
extern char *program_invocation_name;

#ifdef __cplusplus
}
#endif
