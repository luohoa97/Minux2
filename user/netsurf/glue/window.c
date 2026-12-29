/* A window for NetSurf: a surface of libnsfb inside a window of Weston's toolkit.
 *
 * NetSurf draws into plain memory and asks for events. The toolkit wants to run the
 * program itself, so it runs whenever NetSurf waits for an event, and stops when there
 * is one or the time is up. */

#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include <linux/input.h>
#include <sys/timerfd.h>
#include <xkbcommon/xkbcommon-keysyms.h>

#include "libnsfb.h"
#include "libnsfb_event.h"
#include "libnsfb_plot.h"
#include "nsfb.h"
#include "plot.h"
#include "surface.h"

#include "framebuffer/gui.h"
#include "framebuffer/fbtk.h"
#include "window.h"

/* More than what comes in at once. The oldest stay, because a click needs the
 * movement before it. */
#define MAX_EVENTS 256

/* What a compositor sends for one step of the wheel. */
#define STEP 10

/* Keys that are held down have a number below this. */
#define KEYS 256

static struct {
	nsfb_t *nsfb;
	struct display *display;
	struct window *window;
	struct widget *widget;
	struct toytimer timer;
	bool timer_ready;

	nsfb_event_t events[MAX_EVENTS];
	unsigned first, count;

	/* What NetSurf heard for each key that is down, and whether it thinks that
	 * shift is. */
	int down[KEYS];
	bool shift;
	double wheel;
} screen;

static void
add(nsfb_event_t event)
{
	if (screen.count < MAX_EVENTS) {
		screen.events[(screen.first + screen.count) % MAX_EVENTS] = event;
		screen.count++;
	}
	/* The toolkit stops once it has read all that is there. */
	display_exit(screen.display);
}

static void
add_key(int code, bool down)
{
	add((nsfb_event_t){
		.type = down ? NSFB_EVENT_KEY_DOWN : NSFB_EVENT_KEY_UP,
		.value.keycode = code,
	});
}

static void
set_shift(bool down)
{
	if (screen.shift != down) {
		add_key(NSFB_KEY_LSHIFT, down);
		screen.shift = down;
	}
}

/* Keys that aren't text. */
static int
named_key(uint32_t symbol)
{
	static const struct {
		uint32_t symbol;
		int code;
	} KEYS_BY_NAME[] = {
		{ XKB_KEY_BackSpace, NSFB_KEY_BACKSPACE },
		{ XKB_KEY_Tab, NSFB_KEY_TAB },
		{ XKB_KEY_ISO_Left_Tab, NSFB_KEY_TAB },
		{ XKB_KEY_Return, NSFB_KEY_RETURN },
		{ XKB_KEY_KP_Enter, NSFB_KEY_RETURN },
		{ XKB_KEY_Escape, NSFB_KEY_ESCAPE },
		{ XKB_KEY_Delete, NSFB_KEY_DELETE },
		{ XKB_KEY_Up, NSFB_KEY_UP },
		{ XKB_KEY_Down, NSFB_KEY_DOWN },
		{ XKB_KEY_Left, NSFB_KEY_LEFT },
		{ XKB_KEY_Right, NSFB_KEY_RIGHT },
		{ XKB_KEY_Home, NSFB_KEY_HOME },
		{ XKB_KEY_End, NSFB_KEY_END },
		{ XKB_KEY_Page_Up, NSFB_KEY_PAGEUP },
		{ XKB_KEY_Page_Down, NSFB_KEY_PAGEDOWN },
		{ XKB_KEY_Control_L, NSFB_KEY_LCTRL },
		{ XKB_KEY_Control_R, NSFB_KEY_RCTRL },
	};

	for (size_t i = 0; i < sizeof KEYS_BY_NAME / sizeof *KEYS_BY_NAME; i++) {
		if (KEYS_BY_NAME[i].symbol == symbol)
			return KEYS_BY_NAME[i].code;
	}
	return NSFB_KEY_UNKNOWN;
}

static void
key_handler(struct window *window, struct input *input, uint32_t time, uint32_t key,
	    uint32_t symbol, enum wl_keyboard_key_state state, void *data)
{
	bool held = input_get_modifiers(input) & MOD_SHIFT_MASK;
	int code;

	if (key >= KEYS)
		return;
	if (symbol == XKB_KEY_Shift_L || symbol == XKB_KEY_Shift_R) {
		set_shift(state == WL_KEYBOARD_KEY_STATE_PRESSED);
		return;
	}
	if (state == WL_KEYBOARD_KEY_STATE_RELEASED) {
		if (screen.down[key] != NSFB_KEY_UNKNOWN)
			add_key(screen.down[key], false);
		screen.down[key] = NSFB_KEY_UNKNOWN;
		return;
	}

	code = named_key(symbol);
	if (code != NSFB_KEY_UNKNOWN) {
		set_shift(held);
	} else if (input_get_modifiers(input) & MOD_CONTROL_MASK) {
		code = symbol >= 'A' && symbol <= 'Z' ? symbol - 'A' + 'a' : symbol;
	} else {
		/* NetSurf turns keys into text itself, for one keyboard only. The
		 * toolkit knows the real one, so look for a key that NetSurf turns
		 * into the same text. */
		for (int shift = 0; shift < 2 && code == NSFB_KEY_UNKNOWN; shift++) {
			int modifiers = shift ? FBTK_MOD_LSHIFT : FBTK_MOD_CLEAR;
			for (int each = ' '; each < NSFB_KEY_DELETE; each++) {
				if (fbtk_keycode_to_ucs4(each, modifiers) == (int)symbol) {
					set_shift(shift);
					code = each;
					break;
				}
			}
		}
	}
	if (code <= NSFB_KEY_UNKNOWN || code >= NSFB_KEY_MOUSE_1)
		return;
	screen.down[key] = code;
	add_key(code, true);
}

static void
move(struct widget *widget, float x, float y)
{
	struct rectangle place;

	widget_get_allocation(widget, &place);
	add((nsfb_event_t){
		.type = NSFB_EVENT_MOVE_ABSOLUTE,
		.value.vector = { (int)x - place.x, (int)y - place.y, 0 },
	});
}

static int
enter_handler(struct widget *widget, struct input *input, float x, float y, void *data)
{
	move(widget, x, y);
	return CURSOR_LEFT_PTR;
}

static int
motion_handler(struct widget *widget, struct input *input, uint32_t time, float x, float y,
	       void *data)
{
	move(widget, x, y);
	return CURSOR_LEFT_PTR;
}

static void
button_handler(struct widget *widget, struct input *input, uint32_t time, uint32_t button,
	       enum wl_pointer_button_state state, void *data)
{
	int code;

	switch (button) {
	case BTN_LEFT:
		code = NSFB_KEY_MOUSE_1;
		break;
	case BTN_MIDDLE:
		code = NSFB_KEY_MOUSE_2;
		break;
	case BTN_RIGHT:
		code = NSFB_KEY_MOUSE_3;
		break;
	default:
		return;
	}
	add_key(code, state == WL_POINTER_BUTTON_STATE_PRESSED);
}

static void
axis_handler(struct widget *widget, struct input *input, uint32_t time, uint32_t axis,
	     wl_fixed_t value, void *data)
{
	if (axis != WL_POINTER_AXIS_VERTICAL_SCROLL)
		return;
	screen.wheel += wl_fixed_to_double(value);
	while (screen.wheel >= STEP || screen.wheel <= -STEP) {
		int code = screen.wheel > 0 ? NSFB_KEY_MOUSE_5 : NSFB_KEY_MOUSE_4;

		add_key(code, true);
		add_key(code, false);
		screen.wheel -= screen.wheel > 0 ? STEP : -STEP;
	}
}

static void
resize_handler(struct widget *widget, int32_t width, int32_t height, void *data)
{
	unsigned last = (screen.first + screen.count - 1) % MAX_EVENTS;

	/* Only the newest size matters, and each one takes NetSurf a while. */
	if (screen.count > 0 && screen.events[last].type == NSFB_EVENT_RESIZE)
		screen.count--;
	else if (screen.count == MAX_EVENTS)
		return;
	add((nsfb_event_t){
		.type = NSFB_EVENT_RESIZE,
		.value.resize = { width, height },
	});
}

static void
close_handler(void *data)
{
	add((nsfb_event_t){
		.type = NSFB_EVENT_CONTROL,
		.value.controlcode = NSFB_CONTROL_QUIT,
	});
}

static void
redraw_handler(struct widget *widget, void *data)
{
	nsfb_t *nsfb = screen.nsfb;
	struct rectangle place;
	cairo_surface_t *picture;
	cairo_t *cairo;

	widget_get_allocation(widget, &place);
	picture = cairo_image_surface_create_for_data(nsfb->ptr, CAIRO_FORMAT_RGB24,
						      nsfb->width, nsfb->height,
						      nsfb->linelen);
	cairo = widget_cairo_create(widget);
	cairo_rectangle(cairo, place.x, place.y, place.width, place.height);
	cairo_clip(cairo);
	cairo_set_operator(cairo, CAIRO_OPERATOR_SOURCE);
	/* While the window grows, NetSurf's picture is still too small. */
	cairo_set_source_rgb(cairo, 1, 1, 1);
	cairo_paint(cairo);
	cairo_set_source_surface(cairo, picture, place.x, place.y);
	cairo_rectangle(cairo, place.x, place.y, nsfb->width, nsfb->height);
	cairo_fill(cairo);
	cairo_destroy(cairo);
	cairo_surface_destroy(picture);
}

static void
time_is_up(struct toytimer *timer)
{
	display_exit(screen.display);
}

static int
window_geometry(nsfb_t *nsfb, int width, int height, enum nsfb_format_e format)
{
	uint8_t *memory;

	/* The only format that Cairo and libnsfb share. */
	if (format != NSFB_FMT_ANY && format != NSFB_FMT_XRGB8888)
		return -1;
	if (width <= 0)
		width = nsfb->width;
	if (height <= 0)
		height = nsfb->height;
	memory = calloc(height, (size_t)width * 4);
	if (memory == NULL)
		return -1;
	free(nsfb->ptr);
	nsfb->ptr = memory;
	nsfb->width = width;
	nsfb->height = height;
	nsfb->linelen = width * 4;
	nsfb->format = NSFB_FMT_XRGB8888;
	select_plotters(nsfb);
	return 0;
}

static int
window_initialise(nsfb_t *nsfb)
{
	char name[] = "netsurf";
	char *arguments[] = { name, NULL };
	int count = 1;

	/* NetSurf has only one. */
	if (screen.display != NULL)
		return -1;
	screen.nsfb = nsfb;
	screen.display = display_create(&count, arguments);
	if (screen.display == NULL)
		return -1;
	toytimer_init(&screen.timer, CLOCK_MONOTONIC, screen.display, time_is_up);

	screen.window = window_create(screen.display);
	screen.widget = window_frame_create(screen.window, NULL);
	window_set_title(screen.window, "NetSurf");
	window_set_appid(screen.window, "netsurf");
	window_set_key_handler(screen.window, key_handler);
	window_set_close_handler(screen.window, close_handler);
	widget_set_redraw_handler(screen.widget, redraw_handler);
	widget_set_resize_handler(screen.widget, resize_handler);
	widget_set_enter_handler(screen.widget, enter_handler);
	widget_set_motion_handler(screen.widget, motion_handler);
	widget_set_button_handler(screen.widget, button_handler);
	widget_set_axis_handler(screen.widget, axis_handler);
	window_frame_set_child_size(screen.widget, nsfb->width, nsfb->height);
	return 0;
}

static int
window_finalise(nsfb_t *nsfb)
{
	if (nsfb == screen.nsfb) {
		toytimer_fini(&screen.timer);
		window_destroy(screen.window);
		display_destroy(screen.display);
		memset(&screen, 0, sizeof screen);
	}
	free(nsfb->ptr);
	nsfb->ptr = NULL;
	return 0;
}

/* Starts the timer that ends display_run. */
static void
start_timer(int timeout)
{
	/* A timer of 0 would never end. One that should have ended long ago ends at once,
	 * but the shortest one lasts until the kernel's clock moves, up to 10 ms. NetSurf
	 * asks for no time at all after every ten elements of a page. */
	struct itimerspec past = { .it_value.tv_nsec = 1 };

	if (timeout > 0)
		toytimer_arm_once_usec(&screen.timer, timeout * 1000);
	else
		timerfd_settime(screen.timer.fd, TFD_TIMER_ABSTIME, &past, NULL);
}

static bool
window_input(nsfb_t *nsfb, nsfb_event_t *event, int timeout)
{
	if (screen.count == 0) {
		/* Even without any time, the toolkit has to look once at what the
		 * compositor sent. */
		if (timeout >= 0)
			start_timer(timeout);
		display_run(screen.display);
		toytimer_disarm(&screen.timer);
	}
	if (screen.count == 0)
		return false;
	*event = screen.events[screen.first];
	screen.first = (screen.first + 1) % MAX_EVENTS;
	screen.count--;
	return true;
}

static int
window_update(nsfb_t *nsfb, nsfb_bbox_t *box)
{
	widget_schedule_redraw(screen.widget);
	return 0;
}

const nsfb_surface_rtns_t window_rtns = {
	.initialise = window_initialise,
	.finalise = window_finalise,
	.geometry = window_geometry,
	.input = window_input,
	.update = window_update,
};

NSFB_SURFACE_DEF(window, NSFB_SURFACE_WL, &window_rtns)
