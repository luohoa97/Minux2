/* Files that nano wasn't started with.
 *
 * To save under another name, nano only has to open that, and the C library asks the user with
 * the file picker, because nano's needs say `picker paths`. But before it reads a file, nano
 * looks whether that's there, and it can't see any others. So this asks first. It also says
 * what to do where there's no picker, and replaces nano's own browser, which would only find
 * empty directories.
 *
 * Control and C stays an ordinary key all the time. While it writes or reads a file, nano would
 * have it be a signal, but on Minux, that ends a program from outside, with all of its text.
 *
 * The linker's `--wrap` puts these functions in front of nano's own, whose source is
 * unchanged. */

#include "prototypes.h"

#include <errno.h>
#include <limits.h>
#include <string.h>
#include <unistd.h>

#include <minux/picker.h>

/* Longer messages don't fit on the screen. */
#define ROOM 4096

int __real_do_prompt(int menu, const char *provided, linestruct **history_list,
		     void (*refresh_func)(void), const char *msg, ...);
void __real_statusline(message_type importance, const char *msg, ...);
bool __real_open_buffer(const char *filename, bool new_one);

static bool
has_picker(void)
{
	return minux_picker_answer() >= 0 || errno != EPERM;
}

/* Returns the path of what the user picked, or null. Then the status bar says why, unless
 * they don't want to. */
static char *
pick(const char *typed)
{
	char path[PATH_MAX];
	int result, why;

	statusbar("Waiting for the file picker...");
	/* Another size of the window shouldn't stop this. */
	block_sigwinch(TRUE);
	result = minux_picker_open_path(typed, path, sizeof path);
	why = errno;
	block_sigwinch(FALSE);
	if (result == 0)
		return copy_of(path);
	if (why == EPERM)
		statusline(ALERT, "Without a desktop, nano only opens files you start it with");
	else if (why == EBUSY)
		statusline(ALERT, "The file picker is already open for something else");
	else if (why != ECANCELED)
		statusline(ALERT, "The file picker failed: %s", strerror(why));
	return NULL;
}

int
__wrap_do_prompt(int menu, const char *provided, linestruct **history_list,
		 void (*refresh_func)(void), const char *msg, ...)
{
	char text[ROOM];
	char *path, *picked;
	va_list all;
	int response;

	va_start(all, msg);
	vsnprintf(text, sizeof text, msg, all);
	va_end(all);
	response = __real_do_prompt(menu, provided, history_list, refresh_func, "%s", text);
	if (menu != MINSERTFILE || response != 0)
		return response;
	path = expand_leading_tilde(answer);
	if (access(path, F_OK) < 0) {
		picked = pick(path);
		if (picked == NULL)
			response = -1;
		else
			answer = free_and_assign(answer, picked);
	}
	free(path);
	return response;
}

char *
__wrap_browse_in(const char *path)
{
	return pick("./");
}

void
__wrap_statusline(message_type importance, const char *msg, ...)
{
	int why = errno;
	char text[ROOM];
	va_list all;

	va_start(all, msg);
	vsnprintf(text, sizeof text, msg, all);
	va_end(all);
	if (strncmp(msg, "Error writing %s:", 17) == 0) {
		if (why == ECANCELED)
			strcpy(text, "Not saved");
		else if (why == EBUSY)
			strcpy(text, "Not saved: the file picker is already open for something else");
		else if (why == EACCES && !has_picker())
			strcpy(text, "Without a desktop, nano only saves files you start it with");
	}
	__real_statusline(importance, "%s", text);
	errno = why;
}

void
__wrap_install_handler_for_Ctrl_C(void)
{
}

void
__wrap_restore_handler_for_Ctrl_C(void)
{
}

/* Nobody should find that out when it's too late. */
bool
__wrap_open_buffer(const char *filename, bool new_one)
{
	bool result = __real_open_buffer(filename, new_one);

	if (*filename == '\0' && !we_are_running && !has_picker())
		statusline(AHEM, "To save something here, start nano with a name: nano FILE");
	return result;
}
