/* Minux has no graphics card drivers. */

#pragma once

#include <stddef.h>
#include <stdint.h>

static inline char *drmGetFormatModifierName(uint64_t modifier) { return NULL; }
static inline char *drmGetFormatModifierVendor(uint64_t modifier) { return NULL; }
