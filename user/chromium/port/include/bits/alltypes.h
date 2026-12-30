/* Included many times. It defines __BYTE_ORDER, and some code then wants these too. */
#include_next <bits/alltypes.h>
#ifndef __LITTLE_ENDIAN
#define __LITTLE_ENDIAN 1234
#define __BIG_ENDIAN 4321
#endif
