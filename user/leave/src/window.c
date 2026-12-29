/* The window that asks, with Weston's toolkit and Cairo. */

#include <stdlib.h>

#include <linux/input.h>
#include <xkbcommon/xkbcommon.h>

#include "window.h"

#define WIDTH 340
#define HEIGHT 130
#define GAP 16
#define LINE 32
#define BUTTON 100

static struct {
	struct display *display;
	struct widget *widget;
	bool leaves;
} screen;

struct places {
	struct rectangle all, title, text, cancel, leave;
};

bool
leave_ask(void);

static struct places
places(void)
{
	struct places at;

	widget_get_allocation(screen.widget, &at.all);
	at.title = (struct rectangle){ at.all.x + GAP, at.all.y + GAP, at.all.width - 2 * GAP, 22 };
	at.text = at.title;
	at.text.y += 26;
	at.leave = (struct rectangle){ at.all.x + at.all.width - GAP - BUTTON,
				       at.all.y + at.all.height - GAP - LINE, BUTTON, LINE };
	at.cancel = at.leave;
	at.cancel.x -= BUTTON + GAP / 2;
	return at;
}

static bool
is_in(struct rectangle place, int x, int y)
{
	return x >= place.x && x < place.x + place.width && y >= place.y &&
	       y < place.y + place.height;
}

static void
write_text(cairo_t *cairo, struct rectangle place, bool is_centered, const char *text)
{
	cairo_font_extents_t font;
	cairo_text_extents_t size;

	cairo_font_extents(cairo, &font);
	cairo_text_extents(cairo, text, &size);
	cairo_move_to(cairo,
		      (int)(place.x + (is_centered ? (place.width - size.x_advance) / 2 : 0)),
		      (int)(place.y + (place.height + font.ascent - font.descent) / 2));
	cairo_show_text(cairo, text);
}

static void
button(cairo_t *cairo, struct rectangle place, const char *text, bool is_main)
{
	double light = is_main ? 1 : 0.1;

	if (is_main)
		cairo_set_source_rgb(cairo, 0.25, 0.47, 0.91);
	else
		cairo_set_source_rgb(cairo, 0.86, 0.86, 0.86);
	cairo_rectangle(cairo, place.x, place.y, place.width, place.height);
	cairo_fill(cairo);
	cairo_set_source_rgb(cairo, light, light, light);
	write_text(cairo, place, true, text);
}

static void
redraw_handler(struct widget *widget, void *data)
{
	struct places at = places();
	cairo_t *cairo = widget_cairo_create(widget);

	cairo_rectangle(cairo, at.all.x, at.all.y, at.all.width, at.all.height);
	cairo_clip(cairo);
	cairo_set_source_rgb(cairo, 0.96, 0.96, 0.96);
	cairo_paint(cairo);
	cairo_set_source_rgb(cairo, 0.1, 0.1, 0.1);
	cairo_select_font_face(cairo, "sans-serif", CAIRO_FONT_SLANT_NORMAL,
			       CAIRO_FONT_WEIGHT_BOLD);
	cairo_set_font_size(cairo, 16);
	write_text(cairo, at.title, false, "Log out?");
	cairo_select_font_face(cairo, "sans-serif", CAIRO_FONT_SLANT_NORMAL,
			       CAIRO_FONT_WEIGHT_NORMAL);
	cairo_set_font_size(cairo, 14);
	write_text(cairo, at.text, false, "All your open programs will end.");
	button(cairo, at.cancel, "Cancel", false);
	button(cairo, at.leave, "Log out", true);
	cairo_destroy(cairo);
}

static void
answer(bool leaves)
{
	screen.leaves = leaves;
	display_exit(screen.display);
}

static void
key_handler(struct window *window, struct input *input, uint32_t time, uint32_t key,
	    uint32_t symbol, enum wl_keyboard_key_state state, void *data)
{
	if (state == WL_KEYBOARD_KEY_STATE_RELEASED)
		return;
	if (symbol == XKB_KEY_Return || symbol == XKB_KEY_KP_Enter)
		answer(true);
	else if (symbol == XKB_KEY_Escape)
		answer(false);
}

static void
button_handler(struct widget *widget, struct input *input, uint32_t time, uint32_t button,
	       enum wl_pointer_button_state state, void *data)
{
	struct places at = places();
	int x, y;

	if (button != BTN_LEFT || state != WL_POINTER_BUTTON_STATE_PRESSED)
		return;
	input_get_position(input, &x, &y);
	if (is_in(at.leave, x, y))
		answer(true);
	else if (is_in(at.cancel, x, y))
		answer(false);
}

static void
close_handler(void *data)
{
	answer(false);
}

bool
leave_ask(void)
{
	char name[] = "leave";
	char *arguments[] = { name, NULL };
	int count = 1;
	struct window *window;

	/* libwayland insists, but the connection leads to the compositor whatever this says. */
	setenv("XDG_RUNTIME_DIR", "/run", 1);
	screen.display = display_create(&count, arguments);
	if (screen.display == NULL)
		return false;
	window = window_create(screen.display);
	screen.widget = window_frame_create(window, NULL);
	window_set_title(window, "Log out");
	window_set_appid(window, "leave");
	window_set_key_handler(window, key_handler);
	window_set_close_handler(window, close_handler);
	widget_set_redraw_handler(screen.widget, redraw_handler);
	widget_set_button_handler(screen.widget, button_handler);
	window_frame_set_child_size(screen.widget, WIDTH, HEIGHT);
	display_run(screen.display);
	return screen.leaves;
}
