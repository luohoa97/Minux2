// See KX11Extras. This is what LXQt uses to ask whether the screen is locked.
#pragma once

#include "../../minux-x11.h"

typedef unsigned long Atom;

struct XScreenSaverInfo
{
    int state;
};

enum { Success, ScreenSaverOn };
enum { None, AnyPropertyType = 0, False = 0 };

inline unsigned long DefaultRootWindow(Display *) { return 0; }
inline XScreenSaverInfo *XScreenSaverAllocInfo() { return nullptr; }
inline void XScreenSaverQueryInfo(Display *, unsigned long, XScreenSaverInfo *) {}
inline Atom XInternAtom(Display *, const char *, bool) { return 0; }
inline int XGetWindowProperty(Display *, unsigned long, Atom, long, long, int, Atom, Atom *,
                              int *, unsigned long *, unsigned long *, unsigned char **)
{
    return 1;
}
extern "C" inline int XFree(void *) { return 0; }
