#ifndef _RESOLV_H
#define _RESOLV_H

// Programs can't ask name servers themselves here. The network service does that for
// `getaddrinfo`. Some programs only include this for what it includes.
#include <netinet/in.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/types.h>

#endif
