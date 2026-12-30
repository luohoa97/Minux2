/* Stands in for udev, which finds Linux's devices. Here `udev_new` finds nothing to ask. */
#pragma once

#include <sys/types.h>

struct udev;
struct udev_device;
struct udev_enumerate;
struct udev_list_entry;
struct udev_monitor;

static inline struct udev *udev_new(void) { return 0; }
static inline struct udev *udev_unref(struct udev *udev) { return 0; }

static inline struct udev_enumerate *udev_enumerate_new(struct udev *udev) { return 0; }
static inline struct udev_enumerate *udev_enumerate_unref(struct udev_enumerate *all) { return 0; }
static inline int udev_enumerate_add_match_subsystem(struct udev_enumerate *all, const char *name) { return -1; }
static inline int udev_enumerate_add_match_sysname(struct udev_enumerate *all, const char *name) { return -1; }
static inline int udev_enumerate_scan_devices(struct udev_enumerate *all) { return -1; }
static inline struct udev_list_entry *udev_enumerate_get_list_entry(struct udev_enumerate *all) { return 0; }
static inline struct udev_list_entry *udev_list_entry_get_next(struct udev_list_entry *entry) { return 0; }
static inline const char *udev_list_entry_get_name(struct udev_list_entry *entry) { return 0; }
static inline const char *udev_list_entry_get_value(struct udev_list_entry *entry) { return 0; }
#define udev_list_entry_foreach(entry, first) for (entry = first; entry; entry = udev_list_entry_get_next(entry))

static inline struct udev_device *udev_device_new_from_syspath(struct udev *udev, const char *path) { return 0; }
static inline struct udev_device *udev_device_unref(struct udev_device *device) { return 0; }
static inline struct udev_device *udev_device_get_parent_with_subsystem_devtype(struct udev_device *device, const char *subsystem, const char *type) { return 0; }
static inline struct udev_list_entry *udev_device_get_properties_list_entry(struct udev_device *device) { return 0; }
static inline const char *udev_device_get_action(struct udev_device *device) { return 0; }
static inline const char *udev_device_get_devnode(struct udev_device *device) { return 0; }
static inline dev_t udev_device_get_devnum(struct udev_device *device) { return 0; }
static inline const char *udev_device_get_devpath(struct udev_device *device) { return 0; }
static inline const char *udev_device_get_property_value(struct udev_device *device, const char *key) { return 0; }
static inline const char *udev_device_get_sysattr_value(struct udev_device *device, const char *name) { return 0; }
static inline const char *udev_device_get_sysname(struct udev_device *device) { return 0; }

static inline struct udev_monitor *udev_monitor_new_from_netlink(struct udev *udev, const char *name) { return 0; }
static inline struct udev_monitor *udev_monitor_unref(struct udev_monitor *monitor) { return 0; }
static inline int udev_monitor_filter_add_match_subsystem_devtype(struct udev_monitor *monitor, const char *subsystem, const char *type) { return -1; }
static inline int udev_monitor_enable_receiving(struct udev_monitor *monitor) { return -1; }
static inline int udev_monitor_get_fd(struct udev_monitor *monitor) { return -1; }
static inline struct udev_device *udev_monitor_receive_device(struct udev_monitor *monitor) { return 0; }
