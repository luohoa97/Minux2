/* What Linux has and Minux has not. */
#pragma once
#include_next <malloc.h>
struct mallinfo {
    int arena, ordblks, smblks, hblks, hblkhd, usmblks, fsmblks, uordblks, fordblks, keepcost;
};
/* The C library doesn't count, so all of it is zero. */
static inline struct mallinfo mallinfo(void) {
    struct mallinfo none = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0};
    return none;
}
