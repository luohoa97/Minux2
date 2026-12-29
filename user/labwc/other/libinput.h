/* The names that labwc's settings use from libinput, with the same values. Minux has its own
 * input drivers, so nothing here can touch a real device. */
#pragma once

enum libinput_config_send_events_mode {
	LIBINPUT_CONFIG_SEND_EVENTS_ENABLED = 0,
	LIBINPUT_CONFIG_SEND_EVENTS_DISABLED = 1 << 0,
	LIBINPUT_CONFIG_SEND_EVENTS_DISABLED_ON_EXTERNAL_MOUSE = 1 << 1,
};
enum libinput_config_tap_state {
	LIBINPUT_CONFIG_TAP_DISABLED,
	LIBINPUT_CONFIG_TAP_ENABLED,
};
enum libinput_config_tap_button_map {
	LIBINPUT_CONFIG_TAP_MAP_LRM,
	LIBINPUT_CONFIG_TAP_MAP_LMR,
};
enum libinput_config_clickfinger_button_map {
	LIBINPUT_CONFIG_CLICKFINGER_MAP_LRM,
	LIBINPUT_CONFIG_CLICKFINGER_MAP_LMR,
};
enum libinput_config_drag_state {
	LIBINPUT_CONFIG_DRAG_DISABLED,
	LIBINPUT_CONFIG_DRAG_ENABLED,
};
enum libinput_config_drag_lock_state {
	LIBINPUT_CONFIG_DRAG_LOCK_DISABLED,
	LIBINPUT_CONFIG_DRAG_LOCK_ENABLED,
};
enum libinput_config_accel_profile {
	LIBINPUT_CONFIG_ACCEL_PROFILE_NONE = 0,
	LIBINPUT_CONFIG_ACCEL_PROFILE_FLAT = 1 << 0,
	LIBINPUT_CONFIG_ACCEL_PROFILE_ADAPTIVE = 1 << 1,
	LIBINPUT_CONFIG_ACCEL_PROFILE_CUSTOM = 1 << 2,
};
enum libinput_config_accel_type {
	LIBINPUT_ACCEL_TYPE_FALLBACK,
	LIBINPUT_ACCEL_TYPE_MOTION,
	LIBINPUT_ACCEL_TYPE_SCROLL,
};
enum libinput_config_middle_emulation_state {
	LIBINPUT_CONFIG_MIDDLE_EMULATION_DISABLED,
	LIBINPUT_CONFIG_MIDDLE_EMULATION_ENABLED,
};
enum libinput_config_dwt_state {
	LIBINPUT_CONFIG_DWT_DISABLED,
	LIBINPUT_CONFIG_DWT_ENABLED,
};
enum libinput_config_click_method {
	LIBINPUT_CONFIG_CLICK_METHOD_NONE = 0,
	LIBINPUT_CONFIG_CLICK_METHOD_BUTTON_AREAS = 1 << 0,
	LIBINPUT_CONFIG_CLICK_METHOD_CLICKFINGER = 1 << 1,
};
enum libinput_config_scroll_method {
	LIBINPUT_CONFIG_SCROLL_NO_SCROLL = 0,
	LIBINPUT_CONFIG_SCROLL_2FG = 1 << 0,
	LIBINPUT_CONFIG_SCROLL_EDGE = 1 << 1,
	LIBINPUT_CONFIG_SCROLL_ON_BUTTON_DOWN = 1 << 2,
};
enum libinput_config_status {
	LIBINPUT_CONFIG_STATUS_SUCCESS,
	LIBINPUT_CONFIG_STATUS_UNSUPPORTED,
	LIBINPUT_CONFIG_STATUS_INVALID,
};

struct libinput_config_accel;
