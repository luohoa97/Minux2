/* Part of Minux's C library. */
#pragma once

#define RTLD_LAZY 1
#define RTLD_NOW 2
#define RTLD_DEFAULT ((void *)0)

/* There are no shared libraries, so these find nothing. */
void *dlsym(void *library, const char *name);
char *dlerror(void);
