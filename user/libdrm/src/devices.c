/* Which graphics cards there are: one, if this program was handed it. libdrm's own functions
 * read what Linux says about its devices in /sys. */

#include <errno.h>
#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <unistd.h>
#include <xf86drm.h>

/* The same numbers as in the C library's `gpu.rs`. */
#define CARD_MAJOR 226
#define RENDER_MINOR 128
static const char NODE[] = "/dev/dri/renderD128";

static int is_card(dev_t number) {
    return major(number) == CARD_MAJOR && minor(number) == RENDER_MINOR;
}

static int is_open_card(int file) {
    struct stat status;
    return fstat(file, &status) == 0 && S_ISCHR(status.st_mode) && is_card(status.st_rdev);
}

/* drmFreeDevice frees all of it at once. */
static drmDevicePtr describe(void) {
    struct {
        drmDevice device;
        drmPciBusInfo bus;
        drmPciDeviceInfo info;
        char *nodes[DRM_NODE_MAX];
        char name[sizeof NODE];
    } *all = calloc(1, sizeof *all);
    if (!all)
        return NULL;
    memcpy(all->name, NODE, sizeof NODE);
    all->nodes[DRM_NODE_RENDER] = all->name;
    all->device.nodes = all->nodes;
    all->device.available_nodes = 1 << DRM_NODE_RENDER;
    all->device.bustype = DRM_BUS_PCI;
    /* The driver doesn't say in which slot the card is. There is only one. */
    all->device.businfo.pci = &all->bus;
    /* virtio-gpu. */
    all->info.vendor_id = 0x1af4;
    all->info.device_id = 0x1050;
    all->info.subvendor_id = 0x1af4;
    all->info.subdevice_id = 0x1100;
    all->info.revision_id = 1;
    all->device.deviceinfo.pci = &all->info;
    return &all->device;
}

int drmGetDeviceFromDevId(dev_t number, uint32_t flags, drmDevicePtr *device) {
    if (!device || flags & ~DRM_DEVICE_GET_PCI_REVISION)
        return -EINVAL;
    if (!is_card(number))
        return -ENODEV;
    *device = describe();
    return *device ? 0 : -ENOMEM;
}

int drmGetDevice2(int file, uint32_t flags, drmDevicePtr *device) {
    struct stat status;
    if (fstat(file, &status))
        return -errno;
    if (!S_ISCHR(status.st_mode))
        return -EINVAL;
    return drmGetDeviceFromDevId(status.st_rdev, flags, device);
}

int drmGetDevice(int file, drmDevicePtr *device) {
    return drmGetDevice2(file, DRM_DEVICE_GET_PCI_REVISION, device);
}

int drmGetDevices2(uint32_t flags, drmDevicePtr devices[], int room) {
    if (flags & ~DRM_DEVICE_GET_PCI_REVISION)
        return -EINVAL;
    if (access(NODE, R_OK | W_OK))
        return 0;
    if (devices && room > 0) {
        devices[0] = describe();
        if (!devices[0])
            return -ENOMEM;
    }
    return 1;
}

int drmGetDevices(drmDevicePtr devices[], int room) {
    return drmGetDevices2(DRM_DEVICE_GET_PCI_REVISION, devices, room);
}

int drmGetNodeTypeFromDevId(dev_t number) {
    return is_card(number) ? DRM_NODE_RENDER : -EINVAL;
}

int drmGetNodeTypeFromFd(int file) {
    if (is_open_card(file))
        return DRM_NODE_RENDER;
    errno = EINVAL;
    return -1;
}

char *drmGetRenderDeviceNameFromFd(int file) {
    return is_open_card(file) ? strdup(NODE) : NULL;
}

char *drmGetDeviceNameFromFd2(int file) {
    return drmGetRenderDeviceNameFromFd(file);
}

char *drmGetDeviceNameFromFd(int file) {
    return drmGetRenderDeviceNameFromFd(file);
}

/* There is no node that can change the screen. */
char *drmGetPrimaryDeviceNameFromFd(int file) {
    (void)file;
    return NULL;
}
