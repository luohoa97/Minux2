/* `card.c`: the screen as something that the graphics card draws to. All of it needs the
 * `gl-renderer` of Weston. */

#pragma once

#include <stdbool.h>
#include <stdint.h>

#include <pixman.h>

struct weston_compositor;
struct weston_output;

/* The card draws to one of these while the screen shows the other. */
#define CARD_PICTURES 2

struct card_picture {
	/* What Weston draws to. */
	void *renderbuffer;
	/* The same memory, for what Weston doesn't do. */
	unsigned int texture, framebuffer;
	/* What the driver of the screen calls it, or 0. */
	uint32_t number;
	/* What changed since the card drew this one. */
	pixman_region32_t changed;
};

struct card_output {
	struct card_picture pictures[CARD_PICTURES];
	/* The one that comes next. */
	int next;
};

/* Lets Weston draw with the card. Returns false if there is none. */
bool
card_set_up(struct weston_compositor *compositor);

/* `width` and `height` are those of the screen. */
bool
card_enable(struct weston_output *base, struct card_output *output, int width, int height);
void
card_disable(struct weston_output *base, struct card_output *output);

/* The renderer must know the new size already. */
bool
card_make_pictures(struct weston_output *base, struct card_output *output, int width,
		   int height);
void
card_free_pictures(struct weston_output *base, struct card_output *output);

/* Draws what changed, and shows it with a cursor on top, whose colors are 0 where it isn't and
 * opaque elsewhere. Returns whether the screen shows it. */
bool
card_repaint(struct weston_output *base, struct card_output *output, pixman_region32_t *damage,
	     const uint32_t *cursor, const pixman_box32_t *place);

/* Copies the picture that the screen shows. The caller frees it. */
uint32_t *
card_read(struct card_output *output, int width, int height);
