/* libepoxy opens Mesa's libraries when a program first calls OpenGL. In KWin they are built in. */

#include <EGL/egl.h>
#include <string.h>

void *
minux_open_mesa(const char *name, int flags)
{
	static char mesa;

	/* There is only OpenGL ES, and no X11. */
	return strstr(name, "libEGL") || strstr(name, "libGLES") ? &mesa : 0;
}

/* Mesa's own function knows all of them, also those that aren't extensions. */
void *
minux_find_in_mesa(void *library, const char *name)
{
	return (void *)eglGetProcAddress(name);
}
