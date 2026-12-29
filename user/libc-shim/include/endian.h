/* Part of Minux's C library. */
#pragma once

#define __LITTLE_ENDIAN 1234
#define __BIG_ENDIAN 4321
#define __BYTE_ORDER __LITTLE_ENDIAN
#define LITTLE_ENDIAN __LITTLE_ENDIAN
#define BIG_ENDIAN __BIG_ENDIAN
#define BYTE_ORDER __BYTE_ORDER

#define htobe16(number) __builtin_bswap16(number)
#define be16toh(number) __builtin_bswap16(number)
#define htobe32(number) __builtin_bswap32(number)
#define be32toh(number) __builtin_bswap32(number)
#define htobe64(number) __builtin_bswap64(number)
#define be64toh(number) __builtin_bswap64(number)
