/* Part of Minux's C library. */
#pragma once

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Asks the user for a file, in a window of another program. This one learns nothing about
 * directories, lists or real paths. It needs a line `picker` in its file of needs. */

/* Opens a window that asks where to save something. The name is only a suggestion. Returns
 * 0, or -1 with EBUSY while another window is open, or EPERM without a picker. */
int minux_picker_save(const char *name);

/* The same for a document that the program goes on with: it can also read the file. */
int minux_picker_save_document(const char *name);

/* Opens a window that asks which file to open. The program can also change that file, unless
 * its needs say `picker read`. */
int minux_picker_open(void);

/* Never waits. Returns the empty file that the user picked, only to write, or -1 with
 * EAGAIN as long as they didn't, and ECANCELED if they don't want to. */
int minux_picker_answer(void);

/* The same for code that wants a path. It's not the real one, only a place where this
 * program finds the file while it runs, but the name at its end is right. The same file gets
 * the same path again. Also fails with ERANGE if there is no room for it. */
int minux_picker_path(char *path, size_t size);

/* Closes the window. */
void minux_picker_forget(void);

#ifdef __cplusplus
}
#endif
