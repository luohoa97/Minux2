/* Part of Minux's C library. */
#pragma once

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef void *iconv_t;

iconv_t iconv_open(const char *to, const char *from);
size_t iconv(iconv_t conversion, char **from, size_t *from_left, char **to, size_t *to_left);
int iconv_close(iconv_t conversion);

#ifdef __cplusplus
}
#endif
