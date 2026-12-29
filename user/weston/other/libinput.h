/* Weston's frontend wants to set up the devices of libinput. Minux has its own input
 * driver, so there are never any, and nothing calls these. */

#pragma once

#include <stdint.h>

struct libinput_device;

enum libinput_config_accel_profile {
    LIBINPUT_CONFIG_ACCEL_PROFILE_NONE = 0,
    LIBINPUT_CONFIG_ACCEL_PROFILE_FLAT = 1,
    LIBINPUT_CONFIG_ACCEL_PROFILE_ADAPTIVE = 2,
};

enum libinput_config_scroll_method {
    LIBINPUT_CONFIG_SCROLL_NO_SCROLL = 0,
    LIBINPUT_CONFIG_SCROLL_2FG = 1,
    LIBINPUT_CONFIG_SCROLL_EDGE = 2,
    LIBINPUT_CONFIG_SCROLL_ON_BUTTON_DOWN = 4,
};

#define NOTHING(name, ...)                                                                         \
    static inline int libinput_device_##name(struct libinput_device *device, ##__VA_ARGS__) {      \
        return 0;                                                                                  \
    }

NOTHING(config_accel_get_profiles)
NOTHING(config_accel_is_available)
NOTHING(config_accel_set_profile, enum libinput_config_accel_profile profile)
NOTHING(config_accel_set_speed, double speed)
NOTHING(config_dwt_is_available)
NOTHING(config_dwt_set_enabled, int enabled)
NOTHING(config_left_handed_is_available)
NOTHING(config_left_handed_set, int enabled)
NOTHING(config_middle_emulation_is_available)
NOTHING(config_middle_emulation_set_enabled, int enabled)
NOTHING(config_rotation_is_available)
NOTHING(config_rotation_set_angle, unsigned angle)
NOTHING(config_scroll_get_methods)
NOTHING(config_scroll_has_natural_scroll)
NOTHING(config_scroll_set_button, uint32_t button)
NOTHING(config_scroll_set_method, enum libinput_config_scroll_method method)
NOTHING(config_scroll_set_natural_scroll_enabled, int enabled)
NOTHING(config_tap_get_finger_count)
NOTHING(config_tap_set_drag_enabled, int enabled)
NOTHING(config_tap_set_drag_lock_enabled, int enabled)
NOTHING(config_tap_set_enabled, int enabled)

#undef NOTHING

static inline const char *libinput_device_get_name(struct libinput_device *device) {
    return "none";
}
