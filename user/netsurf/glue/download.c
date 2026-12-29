/* Downloads for NetSurf's framebuffer frontend, which has none.
 *
 * NetSurf doesn't get to see any of the user's directories. It asks Minux's picker, the
 * user picks, and NetSurf can write to that one file. Until then, it keeps what arrives in
 * a file of its own. The status bar says how it goes. */

#include <errno.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <minux/picker.h>
#include <nsutils/time.h>

#include "utils/errors.h"
#include "utils/string.h"
#include "utils/url.h"
#include "desktop/download.h"
#include "desktop/gui_internal.h"
#include "netsurf/download.h"
#include "netsurf/misc.h"
#include "netsurf/netsurf.h"
#include "netsurf/window.h"
#include "framebuffer/gui.h"

/* How often to look at the downloads, in milliseconds. */
#define LOOK_EVERY 100
/* How long the status bar says what became of one. */
#define SHOW_RESULT 15000

/* What `src/main.rs` found out: a path for files that nobody else sees, or NULL. */
extern const char *netsurf_early_path;

struct gui_download_window {
	struct download_context *context;
	/* What the web site calls it. The user may have picked another name, but the picker
	 * doesn't tell. */
	char *name;
	unsigned long long size, total;
	/* Has what arrives until the user picked a file, or -1. */
	int early;
	/* The file that the user picked, or -1. */
	int file;
	/* NetSurf says that there is no more to come. */
	bool ended;
	/* Why it can't go on, or an empty text. */
	char problem[128];
	struct gui_download_window *next;
};

static struct {
	struct gui_download_window *all;
	/* The one that the picker asks about, if any. */
	struct gui_download_window *asking;
	/* Whether `look` will run. */
	bool is_scheduled;
	/* What the status bar says about downloads, and until when if that's the end of
	 * one. While it's empty, the bar belongs to NetSurf. */
	char status[256];
	uint64_t until;
} downloads;

/* The frontend's own function for the status bar. */
static void (*set_status)(struct gui_window *window, const char *text);

nserror __real_netsurf_register(struct netsurf_table *table);
nserror __wrap_netsurf_register(struct netsurf_table *table);

static void look(void *unused);

static void
schedule(void)
{
	if (!downloads.is_scheduled)
		downloads.is_scheduled = guit->misc->schedule(LOOK_EVERY, look, NULL) == NSERROR_OK;
}

static void
show(const char *text)
{
	struct gui_window *window;

	if (strcmp(downloads.status, text) == 0)
		return;
	snprintf(downloads.status, sizeof downloads.status, "%s", text);
	for (window = window_list; window != NULL; window = window->next)
		set_status(window, text);
}

/* Links and pages say something there all the time, which has to wait. */
static void
status_unless_busy(struct gui_window *window, const char *text)
{
	if (downloads.status[0] == '\0')
		set_status(window, text);
}

static bool
write_all(int file, const char *data, size_t size)
{
	while (size > 0) {
		ssize_t count = write(file, data, size);

		if (count <= 0)
			return false;
		data += count;
		size -= count;
	}
	return true;
}

static void
fail(struct gui_download_window *download, const char *why)
{
	/* The first problem leads to the others. */
	if (download->problem[0] == '\0')
		snprintf(download->problem, sizeof download->problem, "%s", why);
}

/* Moves what came before the user picked a file. */
static void
move_early(struct gui_download_window *download)
{
	static char part[64 << 10];
	ssize_t count = 0;

	if (download->early < 0)
		return;
	if (lseek(download->early, 0, SEEK_SET) != 0)
		count = -1;
	while (count >= 0 && (count = read(download->early, part, sizeof part)) > 0) {
		if (!write_all(download->file, part, count))
			count = -1;
	}
	if (count < 0)
		fail(download, "the disk is full");
	close(download->early);
	download->early = -1;
}

/* Must not run inside of a call from NetSurf about this download. */
static void
end(struct gui_download_window *download, const char *result)
{
	struct gui_download_window **place = &downloads.all;

	while (*place != download)
		place = &(*place)->next;
	*place = download->next;
	if (downloads.asking == download) {
		minux_picker_forget();
		downloads.asking = NULL;
	}
	if (!download->ended)
		download_context_abort(download->context);
	download_context_destroy(download->context);
	if (download->early >= 0)
		close(download->early);
	if (download->file >= 0)
		close(download->file);
	free(download->name);
	free(download);

	show(result);
	nsu_getmonotonic_ms(&downloads.until);
	downloads.until += SHOW_RESULT;
}

/* Asks where to save the next one, or whether the user picked a file. */
static void
ask(void)
{
	struct gui_download_window *download = downloads.asking;
	int file;

	if (download == NULL) {
		/* The newest is first in the list, but the oldest gets its turn. */
		for (struct gui_download_window *each = downloads.all; each; each = each->next) {
			if (each->file < 0 && each->problem[0] == '\0')
				download = each;
		}
		if (download == NULL)
			return;
		if (minux_picker_save(download->name) == 0)
			downloads.asking = download;
		else if (errno != EBUSY)
			fail(download, "there is nothing to pick a file with");
		return;
	}
	file = minux_picker_answer();
	if (file < 0 && errno == EAGAIN)
		return;
	downloads.asking = NULL;
	if (file >= 0) {
		download->file = file;
		move_early(download);
	} else if (errno == ECANCELED) {
		end(download, "Nothing was saved.");
	} else {
		fail(download, "the file picker is gone");
	}
}

static void
look(void *unused)
{
	struct gui_download_window *download, *next;
	char text[256];
	uint64_t now;

	downloads.is_scheduled = false;
	ask();
	for (download = downloads.all; download != NULL; download = next) {
		next = download->next;
		/* NetSurf shows pages that were cut off, and says nothing. */
		if (download->ended && download->size < download->total)
			fail(download, "the connection broke in the middle");
		if (download->problem[0] != '\0') {
			snprintf(text, sizeof text, "%s: %.60s, %s.",
				 download->file >= 0 ? "Not complete" : "Not saved",
				 download->name, download->problem);
			end(download, text);
		} else if (download->ended && download->file >= 0) {
			snprintf(text, sizeof text, "Saved %.60s, %s, in the file you picked.",
				 download->name, human_friendly_bytesize(download->size));
			end(download, text);
		}
	}

	download = downloads.all;
	if (download != NULL) {
		int length = snprintf(text, sizeof text, "%s %.60s: %s",
				      download->file >= 0 ? "Saving" : "Where to save",
				      download->name, human_friendly_bytesize(download->size));

		if (download->size < download->total)
			snprintf(text + length, sizeof text - length, " of %s",
				 human_friendly_bytesize(download->total));
		show(text);
		schedule();
	} else if (downloads.status[0] != '\0') {
		nsu_getmonotonic_ms(&now);
		if (now >= downloads.until)
			show("");
		else
			schedule();
	}
}

static struct gui_download_window *
download_create(struct download_context *context, struct gui_window *window)
{
	struct gui_download_window *download = calloc(1, sizeof *download);
	const char *name = download_context_get_filename(context);

	if (download == NULL)
		return NULL;
	/* If it's from the address, spaces and so on are still encoded. */
	if (url_unescape(name, 0, NULL, &download->name) != NSERROR_OK)
		download->name = strdup(name);
	if (download->name == NULL) {
		free(download);
		return NULL;
	}
	download->context = context;
	download->total = download_context_get_total_length(context);
	download->file = -1;
	download->early = -1;
	if (netsurf_early_path != NULL) {
		download->early = open(netsurf_early_path, O_RDWR | O_CREAT | O_TRUNC, 0600);
		/* It goes away with the last one who has it open, also after a crash. */
		if (download->early >= 0)
			unlink(netsurf_early_path);
	}
	if (download->early < 0)
		fail(download, "there is no place for it");
	download->next = downloads.all;
	downloads.all = download;
	schedule();
	return download;
}

static nserror
download_data(struct gui_download_window *download, const char *data, unsigned int size)
{
	int file = download->file >= 0 ? download->file : download->early;

	if (download->problem[0] != '\0')
		return NSERROR_SAVE_FAILED;
	if (!write_all(file, data, size)) {
		fail(download, "the disk is full");
		return NSERROR_SAVE_FAILED;
	}
	download->size += size;
	return NSERROR_OK;
}

static void
download_error(struct gui_download_window *download, const char *why)
{
	download->ended = true;
	fail(download, why);
}

static void
download_done(struct gui_download_window *download)
{
	download->ended = true;
}

static struct gui_download_table download_table = {
	.create = download_create,
	.data = download_data,
	.error = download_error,
	.done = download_done,
};

/* The linker leads the frontend's call here, see `build.rs`. */
nserror
__wrap_netsurf_register(struct netsurf_table *table)
{
	table->download = &download_table;
	set_status = table->window->set_status;
	table->window->set_status = status_unless_busy;
	return __real_netsurf_register(table);
}
