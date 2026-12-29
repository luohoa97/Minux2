/* GObject knows how to copy regular expressions, but this GLib doesn't have any. */

#include <glib.h>

GRegex *g_regex_ref(GRegex *regex) { return regex; }
void g_regex_unref(GRegex *regex) {}
GMatchInfo *g_match_info_ref(GMatchInfo *info) { return info; }
void g_match_info_unref(GMatchInfo *info) {}
