#pragma once
#include <netinet/in.h>
struct icmp6_hdr {
    uint8_t icmp6_type, icmp6_code;
    uint16_t icmp6_cksum;
    uint32_t icmp6_data;
};
