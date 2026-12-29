/* See xf86drm.h. */

#pragma once

#include <xf86drm.h>

/* This one returns the error. */
#define drmModeCreateLease(fd, objects, count, flags, lessee) ((void)(lessee), -ENOSYS)
#define drmModeCreateDumbBuffer(fd, width, height, bits, flags, handle, pitch, size) \
	minux_no_drm()
#define drmModeMapDumbBuffer(fd, handle, offset) (*(offset) = 0, minux_no_drm())
#define drmModeDestroyDumbBuffer(fd, handle) minux_no_drm()
