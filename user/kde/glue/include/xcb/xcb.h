/* The names from X11 that KWin mentions also without support for it. */
#pragma once

#include <stdint.h>

typedef struct xcb_connection_t xcb_connection_t;
typedef uint32_t xcb_atom_t;
typedef uint32_t xcb_timestamp_t;
typedef uint32_t xcb_window_t;
#define XCB_ATOM_NONE 0
#define XCB_WINDOW_NONE 0
#define XCB_CURRENT_TIME 0
#define XCB_TIME_CURRENT_TIME 0
typedef struct xcb_generic_event_t xcb_generic_event_t;
