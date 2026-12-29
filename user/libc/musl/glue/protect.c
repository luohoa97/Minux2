/* For programs built with -fstack-protector: a number that changes at every start lies between
   a function's buffers and where it returns to. When it's another one at the end, something
   wrote past a buffer. Only programs that ask for it have this. */

#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>

uintptr_t __stack_chk_guard;

/* Before every other constructor. The lowest byte is 0, so that no text can contain it. */
__attribute__((constructor(101))) static void choose_guard(void) {
    uintptr_t guard;
    if (getentropy(&guard, sizeof guard) != 0)
        abort();
    __stack_chk_guard = guard & ~(uintptr_t)0xff;
}

_Noreturn void __stack_chk_fail(void) {
    static const char message[] = "stack smashing detected\n";
    write(2, message, sizeof message - 1);
    abort();
}
