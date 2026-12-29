#pragma once

#define a_ctz_l(number) __builtin_ctzl(number)
#define a_ctz_64(number) __builtin_ctzll(number)
#define a_clz_64(number) __builtin_clzll(number)
#define a_crash() __builtin_trap()
