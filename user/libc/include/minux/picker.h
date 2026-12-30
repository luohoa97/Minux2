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

/* For a path that someone typed: opens the window with that file, waits until the user picked
 * one, and is then like minux_picker_path. If the path isn't in the user's own directory, the
 * window starts without a name, and with a / at the end, it only starts in that directory.
 * If the user picks a file of that name, it keeps the path that was typed. Fails with EINTR
 * if a signal came in the meantime.
 *
 * With `picker paths` in its needs, a program doesn't have to call anything for this: open and
 * fopen do it when a file in the user's own directory isn't there for the program. The name
 * stays the one that was typed, and what O_EXCL makes, or what is hidden, isn't asked for. But
 * stat never asks, so this function is for programs that look first. */
int minux_picker_open_path(const char *typed, char *path, size_t size);

/* Closes the window. */
void minux_picker_forget(void);

/* Opens a window that asks for a directory, for programs that unpack something or make several
 * files. minux_picker_path then says where the program finds it. It has everything in there, and
 * can change it too, unless its needs say `picker read`. */
int minux_picker_open_directory(void);

#ifdef __cplusplus
}
#endif
