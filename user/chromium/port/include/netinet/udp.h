#pragma once
#include <stdint.h>
struct udphdr {
    union {
        struct { uint16_t uh_sport, uh_dport, uh_ulen, uh_sum; };
        struct { uint16_t source, dest, len, check; };
    };
};
#define UDP_SEGMENT 103
#define UDP_GRO 104
