/* The window of the picker, with Weston's toolkit and Cairo. */

#include <stdint.h>
#include <string.h>

#include <linux/input.h>
#include <xkbcommon/xkbcommon.h>

#include "window.h"

#include "dialog.h"

#define WIDTH 560
#define HEIGHT 420

#define GAP 12
#define LINE 26
#define BUTTON 92

/* What a compositor sends for one step of the wheel. */
#define STEP 10

/* How often to look for calls from other programs, in milliseconds. */
#define LOOK_EVERY 50

/* A double click on "Save" isn't also a yes to replace a file, so that button only works
 * after so many milliseconds. */
#define THINK 600

/* Two clicks on a file within so many milliseconds open it. */
#define DOUBLE_CLICK 400

static struct {
	struct display *display;
	struct window *window;
	struct widget *widget;
	struct toytimer timer;
	/* The first line of the list that is visible. */
	int first;
	double wheel;
	bool asked;
	uint32_t asked_at;
	/* The last click on the list. */
	int clicked;
	uint32_t clicked_at;
} screen;

/* Where everything is, from the upper left corner of the window's inside. */
struct places {
	struct rectangle all, title, up, place, list, label, name, message, cancel, save;
};

static struct places
places(void)
{
	struct places at;
	struct rectangle all;
	int right, bottom;

	widget_get_allocation(screen.widget, &all);
	right = all.x + all.width - GAP;
	bottom = all.y + all.height - GAP;
	at.all = all;
	at.title = (struct rectangle){ all.x + GAP, all.y + GAP, all.width - 2 * GAP, LINE };
	at.up = (struct rectangle){ all.x + GAP, at.title.y + LINE + GAP / 2, 48, LINE };
	at.place = (struct rectangle){ at.up.x + at.up.width + GAP, at.up.y, 0, LINE };
	at.place.width = right - at.place.x;
	at.save = (struct rectangle){ right - BUTTON, bottom - LINE, BUTTON, LINE };
	at.cancel = at.save;
	at.cancel.x -= BUTTON + GAP;
	at.message = (struct rectangle){ all.x + GAP, at.save.y, 0, LINE };
	at.message.width = at.cancel.x - GAP - at.message.x;
	at.label = (struct rectangle){ all.x + GAP, at.save.y - GAP - LINE, 48, LINE };
	at.name = (struct rectangle){ at.place.x, at.label.y, at.place.width, LINE };
	at.list = (struct rectangle){ all.x + GAP, at.up.y + LINE + GAP / 2, 0, 0 };
	at.list.width = right - at.list.x;
	at.list.height = at.name.y - GAP - at.list.y;
	return at;
}

static bool
is_in(struct rectangle place, int x, int y)
{
	return x >= place.x && x < place.x + place.width && y >= place.y &&
	       y < place.y + place.height;
}

static int
visible_items(struct rectangle list)
{
	return list.height > LINE ? list.height / LINE : 1;
}

static void
scroll(int lines)
{
	struct places at = places();
	int last = picker_items() - visible_items(at.list);

	screen.first += lines;
	if (screen.first > last)
		screen.first = last;
	if (screen.first < 0)
		screen.first = 0;
}

static void
box(cairo_t *cairo, struct rectangle place, double r, double g, double b)
{
	cairo_set_source_rgb(cairo, r, g, b);
	cairo_rectangle(cairo, place.x, place.y, place.width, place.height);
	cairo_fill(cairo);
}

static void
border(cairo_t *cairo, struct rectangle place)
{
	cairo_set_source_rgb(cairo, 0.6, 0.6, 0.6);
	cairo_set_line_width(cairo, 1);
	cairo_rectangle(cairo, place.x + 0.5, place.y + 0.5, place.width - 1, place.height - 1);
	cairo_stroke(cairo);
}

static double
width_of(cairo_t *cairo, const char *text)
{
	cairo_text_extents_t size;

	cairo_text_extents(cairo, text, &size);
	return size.x_advance;
}

/* In the middle of the line, and cut off at the end of it. */
static void
write_text(cairo_t *cairo, struct rectangle place, double from, const char *text)
{
	cairo_font_extents_t font;

	cairo_save(cairo);
	cairo_rectangle(cairo, place.x, place.y, place.width, place.height);
	cairo_clip(cairo);
	cairo_font_extents(cairo, &font);
	cairo_move_to(cairo, place.x + from,
		      place.y + (place.height + font.ascent - font.descent) / 2);
	cairo_show_text(cairo, text);
	cairo_restore(cairo);
}

static void
button(cairo_t *cairo, struct rectangle place, const char *text, bool is_main)
{
	if (is_main)
		box(cairo, place, 0.19, 0.38, 0.75);
	else
		box(cairo, place, 0.88, 0.88, 0.88);
	border(cairo, place);
	if (is_main)
		cairo_set_source_rgb(cairo, 1, 1, 1);
	else
		cairo_set_source_rgb(cairo, 0.1, 0.1, 0.1);
	write_text(cairo, place, (place.width - width_of(cairo, text)) / 2, text);
}

/* The text of the name up to a byte. */
static double
width_until(cairo_t *cairo, int end)
{
	char start[1024];

	if (end >= (int)sizeof start)
		end = sizeof start - 1;
	strncpy(start, picker_text(PICKER_NAME), end);
	start[end] = '\0';
	return width_of(cairo, start);
}

static void
draw_name(cairo_t *cairo, struct rectangle place)
{
	const double inside = 6;
	double cursor = width_until(cairo, picker_cursor());
	double selected = width_until(cairo, picker_selected());
	double from = inside;

	/* The cursor always stays visible. */
	if (cursor > place.width - 2 * inside)
		from -= cursor - (place.width - 2 * inside);
	box(cairo, place, 1, 1, 1);
	border(cairo, place);
	cairo_save(cairo);
	cairo_rectangle(cairo, place.x + 1, place.y + 1, place.width - 2, place.height - 2);
	cairo_clip(cairo);
	if (selected > 0) {
		cairo_set_source_rgb(cairo, 0.7, 0.82, 1);
		cairo_rectangle(cairo, place.x + from, place.y + 4, selected, place.height - 8);
		cairo_fill(cairo);
	}
	cairo_set_source_rgb(cairo, 0.1, 0.1, 0.1);
	write_text(cairo, place, from, picker_text(PICKER_NAME));
	cairo_rectangle(cairo, place.x + from + cursor, place.y + 5, 1, place.height - 10);
	cairo_fill(cairo);
	cairo_restore(cairo);
}

static void
draw_list(cairo_t *cairo, struct rectangle list)
{
	int visible = visible_items(list);
	int count = picker_items();

	box(cairo, list, 1, 1, 1);
	cairo_save(cairo);
	cairo_rectangle(cairo, list.x, list.y, list.width, list.height);
	cairo_clip(cairo);
	for (int i = 0; i < visible && screen.first + i < count; i++) {
		struct rectangle line = { list.x, list.y + i * LINE, list.width - 8, LINE };
		bool is_directory;
		const char *name = picker_item(screen.first + i, &is_directory);

		if (is_directory) {
			struct rectangle tab = { line.x + 8, line.y + 6, 7, 3 };
			struct rectangle body = { line.x + 8, line.y + 9, 16, 11 };

			box(cairo, tab, 0.35, 0.55, 0.85);
			box(cairo, body, 0.35, 0.55, 0.85);
		}
		/* Someone who saves has little to do with files that are there. */
		if (is_directory || picker_opens())
			cairo_set_source_rgb(cairo, 0.1, 0.1, 0.1);
		else
			cairo_set_source_rgb(cairo, 0.45, 0.45, 0.45);
		write_text(cairo, line, 32, name);
	}
	if (count > visible) {
		struct rectangle bar = { list.x + list.width - 7, 0, 5, 0 };

		bar.y = list.y + list.height * screen.first / count;
		bar.height = list.height * visible / count;
		box(cairo, bar, 0.7, 0.7, 0.7);
	}
	cairo_restore(cairo);
	border(cairo, list);
}

static void
redraw_handler(struct widget *widget, void *data)
{
	struct places at = places();
	cairo_t *cairo = widget_cairo_create(widget);

	cairo_rectangle(cairo, at.all.x, at.all.y, at.all.width, at.all.height);
	cairo_clip(cairo);
	box(cairo, at.all, 0.96, 0.96, 0.96);

	cairo_select_font_face(cairo, "sans-serif", CAIRO_FONT_SLANT_NORMAL,
			       CAIRO_FONT_WEIGHT_BOLD);
	cairo_set_font_size(cairo, 15);
	cairo_set_source_rgb(cairo, 0.1, 0.1, 0.1);
	write_text(cairo, at.title, 0, picker_text(PICKER_PROGRAM));
	cairo_select_font_face(cairo, "sans-serif", CAIRO_FONT_SLANT_NORMAL,
			       CAIRO_FONT_WEIGHT_NORMAL);
	cairo_set_font_size(cairo, 14);
	if (!picker_is_at_top())
		button(cairo, at.up, "Up", false);
	cairo_set_source_rgb(cairo, 0.1, 0.1, 0.1);
	write_text(cairo, at.place, 0, picker_text(PICKER_PLACE));
	draw_list(cairo, at.list);
	cairo_set_source_rgb(cairo, 0.1, 0.1, 0.1);
	write_text(cairo, at.label, 0, "Name");
	draw_name(cairo, at.name);
	cairo_set_source_rgb(cairo, 0.75, 0.15, 0.1);
	write_text(cairo, at.message, 0, picker_text(PICKER_MESSAGE));
	button(cairo, at.cancel, "Cancel", false);
	if (picker_opens())
		button(cairo, at.save, "Open", true);
	else
		button(cairo, at.save, picker_asks_to_replace() ? "Replace" : "Save", true);
	cairo_destroy(cairo);
}

static void
changed(void)
{
	if (picker_is_over())
		display_exit(screen.display);
	else
		widget_schedule_redraw(screen.widget);
}

static void
save(uint32_t time)
{
	if (picker_asks_to_replace() && screen.asked && time - screen.asked_at < THINK)
		return;
	picker_save();
	screen.asked = picker_asks_to_replace();
	screen.asked_at = time;
}

static void
key_handler(struct window *window, struct input *input, uint32_t time, uint32_t key,
	    uint32_t symbol, enum wl_keyboard_key_state state, void *data)
{
	char text[8];

	if (state == WL_KEYBOARD_KEY_STATE_RELEASED)
		return;
	switch (symbol) {
	case XKB_KEY_Escape:
		picker_cancel();
		break;
	case XKB_KEY_Return:
	case XKB_KEY_KP_Enter:
		/* To replace a file takes the button. */
		if (!picker_asks_to_replace())
			save(time);
		break;
	case XKB_KEY_BackSpace:
		picker_key(PICKER_BACKSPACE);
		break;
	case XKB_KEY_Delete:
		picker_key(PICKER_DELETE);
		break;
	case XKB_KEY_Left:
		picker_key(PICKER_LEFT);
		break;
	case XKB_KEY_Right:
		picker_key(PICKER_RIGHT);
		break;
	case XKB_KEY_Home:
		picker_key(PICKER_HOME);
		break;
	case XKB_KEY_End:
		picker_key(PICKER_END);
		break;
	default:
		if (input_get_modifiers(input) & (MOD_CONTROL_MASK | MOD_ALT_MASK))
			return;
		if (xkb_keysym_to_utf8(symbol, text, sizeof text) <= 1)
			return;
		picker_type(text);
	}
	changed();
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
	if (is_in(at.save, x, y)) {
		save(time);
	} else if (is_in(at.cancel, x, y)) {
		picker_cancel();
	} else if (is_in(at.up, x, y) && !picker_is_at_top()) {
		picker_go_up();
		screen.first = 0;
	} else if (is_in(at.list, x, y)) {
		int i = (y - at.list.y) / LINE;
		bool again = screen.clicked == screen.first + i + 1 &&
			     time - screen.clicked_at < DOUBLE_CLICK;

		screen.clicked = 0;
		if (i >= visible_items(at.list) || screen.first + i >= picker_items()) {
			/* Below the last one. */
		} else if (picker_choose(screen.first + i)) {
			screen.first = 0;
		} else if (again && picker_opens()) {
			save(time);
		} else {
			screen.clicked = screen.first + i + 1;
			screen.clicked_at = time;
		}
	}
	changed();
}

static void
axis_handler(struct widget *widget, struct input *input, uint32_t time, uint32_t axis,
	     wl_fixed_t value, void *data)
{
	if (axis != WL_POINTER_AXIS_VERTICAL_SCROLL)
		return;
	screen.wheel += wl_fixed_to_double(value);
	scroll((int)(screen.wheel / STEP));
	screen.wheel -= (int)(screen.wheel / STEP) * STEP;
	widget_schedule_redraw(screen.widget);
}

static int
motion_handler(struct widget *widget, struct input *input, uint32_t time, float x, float y,
	       void *data)
{
	return is_in(places().name, x, y) ? CURSOR_IBEAM : CURSOR_LEFT_PTR;
}

static int
enter_handler(struct widget *widget, struct input *input, float x, float y, void *data)
{
	return motion_handler(widget, input, 0, x, y, data);
}

static void
resize_handler(struct widget *widget, int32_t width, int32_t height, void *data)
{
	scroll(0);
}

static void
close_handler(void *data)
{
	picker_cancel();
	display_exit(screen.display);
}

static void
look(struct toytimer *timer)
{
	picker_look();
	if (picker_is_over())
		display_exit(screen.display);
	else
		toytimer_arm_once_usec(&screen.timer, LOOK_EVERY * 1000);
}

bool
picker_show(void)
{
	char name[] = "picker";
	char *arguments[] = { name, NULL };
	int count = 1;

	memset(&screen, 0, sizeof screen);
	/* A new connection each time, so that there is none while there is no window. */
	screen.display = display_create(&count, arguments);
	if (screen.display == NULL)
		return false;
	screen.window = window_create(screen.display);
	screen.widget = window_frame_create(screen.window, NULL);
	window_set_title(screen.window, picker_opens() ? "Open a file" : "Save a file");
	window_set_appid(screen.window, "picker");
	window_set_key_handler(screen.window, key_handler);
	window_set_close_handler(screen.window, close_handler);
	widget_set_redraw_handler(screen.widget, redraw_handler);
	widget_set_resize_handler(screen.widget, resize_handler);
	widget_set_enter_handler(screen.widget, enter_handler);
	widget_set_motion_handler(screen.widget, motion_handler);
	widget_set_button_handler(screen.widget, button_handler);
	widget_set_axis_handler(screen.widget, axis_handler);
	window_frame_set_child_size(screen.widget, WIDTH, HEIGHT);
	toytimer_init(&screen.timer, CLOCK_MONOTONIC, screen.display, look);
	toytimer_arm_once_usec(&screen.timer, LOOK_EVERY * 1000);

	display_run(screen.display);

	toytimer_fini(&screen.timer);
	widget_destroy(screen.widget);
	window_destroy(screen.window);
	display_destroy(screen.display);
	return true;
}
