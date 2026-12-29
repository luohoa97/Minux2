/* Which files an address with `file:` can show.
 *
 * NetSurf would open whatever Minux lets it read, and not only when the user types such an
 * address: any web page can put one into a frame. It also takes a file without a known
 * ending for a web page. Its cookies and its log hold what web sites sent, so one of them
 * could leave something there that sends the rest away. Nobody needs any of that, but
 * NetSurf's own pictures, styles and texts come through here as well. */

#include <stdbool.h>
#include <stdlib.h>
#include <string.h>

#include <libwapcaplet/libwapcaplet.h>

#include "utils/corestrings.h"
#include "utils/errors.h"
#include "utils/file.h"
#include "utils/nsurl.h"
#include "content/fetch.h"
#include "content/fetchers.h"
#include "desktop/gui_internal.h"

static const char OWN[] = "/usr/share/netsurf/";

static void *(*open_file)(struct fetch *fetch, struct nsurl *url, bool only_2xx,
			  bool downgrade_tls, const char *post_urlenc,
			  const struct fetch_multipart_data *post_multipart,
			  const char **headers);

nserror __real_fetcher_add(lwc_string *scheme, const struct fetcher_operation_table *ops);
nserror __wrap_fetcher_add(lwc_string *scheme, const struct fetcher_operation_table *ops);

static bool
is_own(struct nsurl *url)
{
	char *path;
	bool result;

	if (guit->file->nsurl_to_path(url, &path) != NSERROR_OK)
		return false;
	/* No name in there has two dots in a row, so this can't lead out of it. */
	result = strncmp(path, OWN, strlen(OWN)) == 0 && strstr(path, "..") == NULL;
	free(path);
	return result;
}

static void *
open_own(struct fetch *fetch, struct nsurl *url, bool only_2xx, bool downgrade_tls,
	 const char *post_urlenc, const struct fetch_multipart_data *post_multipart,
	 const char **headers)
{
	if (!is_own(url))
		return NULL;
	return open_file(fetch, url, only_2xx, downgrade_tls, post_urlenc, post_multipart,
			 headers);
}

/* The linker leads the calls of all kinds of fetchers here, see `build.rs`. */
nserror
__wrap_fetcher_add(lwc_string *scheme, const struct fetcher_operation_table *ops)
{
	struct fetcher_operation_table own = *ops;
	bool is_file;

	if (lwc_string_isequal(scheme, corestring_lwc_file, &is_file) == lwc_error_ok &&
	    is_file) {
		open_file = own.setup;
		own.setup = open_own;
	}
	return __real_fetcher_add(scheme, &own);
}
