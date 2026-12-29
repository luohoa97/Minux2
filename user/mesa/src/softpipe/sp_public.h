/* Mesa has a driver of this name, which draws on the CPU, and `sw_helper.h` starts it for
 * windows whose pictures go through ordinary memory. Here, `readback.c` takes its place. */

#pragma once

struct pipe_screen;
struct sw_winsys;

struct pipe_screen *softpipe_create_screen(struct sw_winsys *winsys);
