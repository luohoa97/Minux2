/* Only for the buttons of libinput's devices, see libinput.h. */

#pragma once

static inline int libevdev_event_code_from_name(unsigned type, const char *name) { return -1; }
