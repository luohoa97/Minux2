/* Part of Minux's C library. */
#pragma once

/* Asks the user for a file, in a window of another program. This one learns nothing about
 * directories, lists or paths. It needs a line `picker` in its file of needs. */

/* Opens a window that asks where to save something. The name is only a suggestion. Returns
 * 0, or -1 with EBUSY while another window is open, or EPERM without a picker. */
int minux_picker_save(const char *name);

/* Never waits. Returns the empty file that the user picked, only to write, or -1 with
 * EAGAIN as long as they didn't, and ECANCELED if they don't want to. */
int minux_picker_answer(void);

/* Closes the window. */
void minux_picker_forget(void);
