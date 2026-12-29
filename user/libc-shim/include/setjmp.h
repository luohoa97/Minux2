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

/* There are no signals whose mask this could keep. */
typedef jmp_buf sigjmp_buf;
#define sigsetjmp(buffer, save) _setjmp(buffer)
#define siglongjmp(buffer, value) _longjmp(buffer, value)

#ifdef __cplusplus
}
#endif
