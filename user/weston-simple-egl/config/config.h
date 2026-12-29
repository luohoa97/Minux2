/* What Weston's build scripts would find out for this one. */

#pragma once

#define _GNU_SOURCE 1
#define ENABLE_EGL 1
#define EGL_NO_X11 1

/* It uses this without its header. */
#include <sys/time.h>
