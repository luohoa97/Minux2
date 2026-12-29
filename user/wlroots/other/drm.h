/* The few names of the Linux kernel's interface for graphics cards that wlroots uses.
 * There is no such interface on Minux, see xf86drm.h. */

#pragma once

#include <linux/types.h>

typedef unsigned int drm_magic_t;

struct drm_syncobj_eventfd {
	__u32 handle;
	__u32 flags;
	__u64 point;
	__s32 fd;
	__u32 pad;
};

#define DRM_CAP_DUMB_BUFFER 0x1
#define DRM_CAP_PRIME 0x5
#define DRM_CAP_SYNCOBJ_TIMELINE 0x14
#define DRM_CLOEXEC O_CLOEXEC
#define DRM_IOCTL_SYNCOBJ_EVENTFD 0
#define DRM_SYNCOBJ_WAIT_FLAGS_WAIT_AVAILABLE (1 << 2)
