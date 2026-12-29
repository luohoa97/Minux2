/* Part of Minux's C library. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

#define AT_HWCAP 16
#define AT_HWCAP2 26

/* Never knows anything, which is what 0 stands for. */
unsigned long getauxval(unsigned long kind);

#ifdef __cplusplus
}
#endif
