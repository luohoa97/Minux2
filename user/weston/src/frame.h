#pragma once

#include <stdint.h>

struct weston_compositor;
struct weston_output;
struct weston_seat;

/* `backend.c`: the size of the screen, if there is one yet. */
bool
minux_frame_size(struct weston_output *output, int *width, int *height);
/* The last picture that Weston drew. The caller frees it. */
uint32_t *
minux_copy_frame(struct weston_output *output);

/* `prompt.c` */
int
minux_allow_prompt(struct weston_compositor *compositor);
void
minux_guard_prompt(struct weston_seat *seat);
