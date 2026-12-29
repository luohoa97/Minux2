/* For toybox. Minux has none of this, so everything here fails. */
#pragma once

struct sockaddr_in {
    unsigned short sin_family, sin_port;
    unsigned sin_addr;
    char sin_zero[8];
};

struct sockaddr_in6 {
    unsigned short sin6_family, sin6_port;
    unsigned sin6_flowinfo;
    unsigned char sin6_addr[16];
    unsigned sin6_scope_id;
};
