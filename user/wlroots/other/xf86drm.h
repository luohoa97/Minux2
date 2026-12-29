/* Minux has no graphics cards. So this has only what wlroots calls in libdrm, and all of
 * it fails. */

#pragma once

#include <drm.h>
#include <errno.h>
#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>

enum { DRM_NODE_PRIMARY, DRM_NODE_CONTROL, DRM_NODE_RENDER, DRM_NODE_MAX };

typedef struct _drmDevice {
	char **nodes;
	int available_nodes;
} drmDevice, *drmDevicePtr;

static inline int
minux_no_drm(void)
{
	errno = ENOSYS;
	return -1;
}

#define drmAuthMagic(fd, magic) minux_no_drm()
#define drmGetMagic(fd, magic) minux_no_drm()
#define drmIsMaster(fd) 0
#define drmIoctl(fd, request, argument) ((void)(argument), minux_no_drm())
#define drmGetCap(fd, capability, value) ((void)(value), minux_no_drm())
#define drmGetNodeTypeFromFd(fd) minux_no_drm()
#define drmGetDevice(fd, device) ((void)(device), minux_no_drm())
#define drmGetDevice2(fd, flags, device) ((void)(device), minux_no_drm())
#define drmGetDevices2(flags, devices, most) ((void)(devices), minux_no_drm())
#define drmGetDeviceFromDevId(id, flags, device) ((void)(device), minux_no_drm())
#define drmFreeDevice(device) ((void)(device))
#define drmPrimeFDToHandle(fd, prime, handle) ((void)(handle), minux_no_drm())
#define drmPrimeHandleToFD(fd, handle, flags, prime) ((void)(prime), minux_no_drm())
#define drmCloseBufferHandle(fd, handle) minux_no_drm()
#define drmSyncobjCreate(fd, flags, handle) (*(handle) = 0, minux_no_drm())
#define drmSyncobjDestroy(fd, handle) ((void)(handle), minux_no_drm())
#define drmSyncobjFDToHandle(fd, object, handle) (*(handle) = 0, minux_no_drm())
#define drmSyncobjHandleToFD(fd, handle, object) (*(object) = -1, minux_no_drm())
#define drmSyncobjImportSyncFile(fd, handle, file) minux_no_drm()
#define drmSyncobjExportSyncFile(fd, handle, file) (*(file) = -1, minux_no_drm())
#define drmSyncobjTransfer(fd, to, to_point, from, from_point, flags) minux_no_drm()
#define drmSyncobjTimelineSignal(fd, handles, points, count) minux_no_drm()
#define drmSyncobjTimelineWait(fd, handles, points, count, limit, flags, first) \
	((void)(points), (void)(flags), minux_no_drm())

static inline char *drmGetFormatName(uint32_t format) { return NULL; }
static inline char *drmGetFormatModifierName(uint64_t modifier) { return NULL; }
static inline char *drmGetDeviceNameFromFd2(int fd) { return NULL; }
static inline char *drmGetPrimaryDeviceNameFromFd(int fd) { return NULL; }
static inline char *drmGetRenderDeviceNameFromFd(int fd) { return NULL; }
