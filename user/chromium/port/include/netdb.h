/* What Linux has and Minux has not. */
#pragma once
#include_next <netdb.h>
#ifndef AI_CANONNAME
#define AI_CANONNAME 2 /* The C library refuses it. */
#endif
#ifndef EAI_NODATA
#define EAI_NODATA -5 /* Never comes. */
#endif
