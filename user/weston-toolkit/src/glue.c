/* What Weston's programs use of libwayland-cursor. There are no cursor themes on Minux,
 * and the compositor draws its own cursor when a program has none. */

#include <stddef.h>

#include "wayland-cursor.h"

struct wl_cursor_theme {
	char unused;
};

struct wl_cursor_theme *
wl_cursor_theme_load(const char *name, int size, struct wl_shm *shm)
{
	/* An empty theme. Without any, the programs would crash. */
	static struct wl_cursor_theme empty;

	return &empty;
}

void
wl_cursor_theme_destroy(struct wl_cursor_theme *theme)
{
}

struct wl_cursor *
wl_cursor_theme_get_cursor(struct wl_cursor_theme *theme, const char *name)
{
	return NULL;
}

/* Nobody has a cursor to pass to these. */
struct wl_buffer *
wl_cursor_image_get_buffer(struct wl_cursor_image *image)
{
	return NULL;
}

int
wl_cursor_frame(struct wl_cursor *cursor, uint32_t time)
{
	return 0;
}

int
wl_cursor_frame_and_duration(struct wl_cursor *cursor, uint32_t time, uint32_t *duration)
{
	*duration = 0;
	return 0;
}
