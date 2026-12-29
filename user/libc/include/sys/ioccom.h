/* Part of Minux's C library. */
#pragma once
#include <sys/ioctl.h>

/* What the BSDs call the directions, for headers that expect one of them here. */
#define IOC_VOID _IOC_NONE
#define IOC_OUT _IOC_READ
#define IOC_IN _IOC_WRITE
#define IOC_INOUT (_IOC_READ | _IOC_WRITE)
