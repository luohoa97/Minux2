#pragma once

#include <stdio.h>

/* There is one thread. */
#define FLOCK(file) ((void)0)
#define FUNLOCK(file) ((void)0)

hidden void __getopt_msg(const char *program, const char *message, const char *option,
                         size_t length);
