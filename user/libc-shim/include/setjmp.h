/* Part of Minux's C library. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

typedef unsigned long jmp_buf[8];

int _setjmp(jmp_buf buffer) __attribute__((returns_twice));
void _longjmp(jmp_buf buffer, int value) __attribute__((noreturn));
void longjmp(jmp_buf buffer, int value) __attribute__((noreturn));

#define setjmp(buffer) _setjmp(buffer)

/* Also what the thread blocks, if `save` isn't 0. */
typedef unsigned long sigjmp_buf[10];

void __sigsetjmp_mask(sigjmp_buf buffer, int save);
void siglongjmp(sigjmp_buf buffer, int value) __attribute__((noreturn));

#define sigsetjmp(buffer, save) (__sigsetjmp_mask(buffer, save), _setjmp(buffer))

#ifdef __cplusplus
}
#endif
