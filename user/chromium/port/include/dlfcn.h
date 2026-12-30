#pragma once
#include_next <dlfcn.h>
/* Finds nothing, since every program is one piece. */
#define RTLD_NEXT ((void *)-1l)
#ifndef RTLD_NODELETE
#define RTLD_NODELETE 0x1000
#endif
#ifndef RTLD_NOLOAD
#define RTLD_NOLOAD 4
#endif
