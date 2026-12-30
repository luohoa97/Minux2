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
#ifndef KEY_KP1
#define KEY_KPASTERISK 55
#define KEY_KP7 71
#define KEY_KP8 72
#define KEY_KP9 73
#define KEY_KPMINUS 74
#define KEY_KP4 75
#define KEY_KP5 76
#define KEY_KP6 77
#define KEY_KPPLUS 78
#define KEY_KP1 79
#define KEY_KP2 80
#define KEY_KP3 81
#define KEY_KP0 82
#define KEY_KPDOT 83
#define KEY_KPENTER 96
#define KEY_KPSLASH 98
#endif
