#pragma once

#include <stdint.h>

struct weston_compositor;
struct weston_output;
struct weston_seat;

/* `backend.c`: the last picture that Weston drew, and its size. */
const uint32_t *
minux_frame(struct weston_output *output, int *width, int *height);

/* `prompt.c` */
int
minux_allow_prompt(struct weston_compositor *compositor);
void
minux_guard_prompt(struct weston_seat *seat);
