/* The one from wlroots, and what KWin needs besides that. */
#pragma once
#include_next <linux/input-event-codes.h>
#define KEY_ZENKAKUHANKAKU 85
#ifndef KEY_LEFTCTRL
#define KEY_LEFTCTRL 29
#define KEY_LEFTSHIFT 42
#define KEY_LEFTALT 56
#define KEY_LEFTMETA 125
#endif
