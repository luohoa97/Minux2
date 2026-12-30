/* Starts programs the ways that GLib has for it. Most of them would call fork() elsewhere. */

#include <glib.h>
#include <glib/gstdio.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

static void
setup(gpointer data)
{
	*(gboolean *)data = TRUE;
}

static void
expect(const char *what, gboolean is_fine, GError *error)
{
	g_print("%s: %s%s\n", what, is_fine ? "ok" : "wrong ", error ? error->message : "");
	if (!is_fine)
		_exit(1);
}

int
main(void)
{
	char *pwd[] = { "pwd", NULL };
	char *echo[] = { "echo", "other name", "said", NULL };
	char *echo_path[] = { "/usr/bin/echo", "echo", "said", NULL };
	char *missing[] = { "no-such-program", NULL };
	char *environment[] = { "PATH=/usr/bin", NULL };
	g_autofree char *place = g_build_filename(g_get_home_dir(), "a directory", NULL);
	g_autofree char *line = g_strconcat(place, "\n", NULL);
	gboolean was_called = FALSE;

	g_mkdir(place, 0755);

	{
		g_autofree char *output = NULL;
		g_autoptr(GError) error = NULL;
		gboolean started = g_spawn_sync(place, pwd, NULL, G_SPAWN_SEARCH_PATH, setup,
				&was_called, &output, NULL, NULL, &error);
		expect("in a directory", started && g_strcmp0(output, line) == 0 && !was_called, error);
	}
	{
		g_autofree char *output = NULL;
		g_autoptr(GError) error = NULL;
		gboolean started = g_spawn_sync(place, pwd, environment,
				G_SPAWN_SEARCH_PATH_FROM_ENVP, NULL, NULL, &output, NULL, NULL, &error);
		expect("from its own PATH", started && g_strcmp0(output, line) == 0, error);
	}
	{
		g_autofree char *output = NULL;
		g_autoptr(GError) error = NULL;
		gboolean started = g_spawn_sync(NULL, echo_path, NULL, G_SPAWN_FILE_AND_ARGV_ZERO,
				NULL, NULL, &output, NULL, NULL, &error);
		expect("with another name", started && g_strcmp0(output, "said\n") == 0, error);
	}
	{
		g_autoptr(GError) error = NULL;
		gboolean started = g_spawn_sync(place, missing, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL,
				NULL, NULL, NULL, &error);
		expect("a missing one", !started
				&& g_error_matches(error, G_SPAWN_ERROR, G_SPAWN_ERROR_NOENT), NULL);
	}
	{
		/* Nobody waits for these two, but the second start does for the first program. */
		g_autoptr(GError) error = NULL;
		GPid first = 0, second = 0;
		gboolean started = g_spawn_async(place, echo, NULL, G_SPAWN_SEARCH_PATH, setup,
				&was_called, &first, &error);
		expect("nobody waits", started && first > 0, error);
		for (int i = 0; i < 100 && waitid(P_PID, first, &(siginfo_t){ 0 },
				WEXITED | WNOWAIT) != 0; i++)
			g_usleep(10000);
		started = g_spawn_async(place, echo, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, &second,
				&error);
		expect("nobody is left", started && waitpid(first, NULL, WNOHANG) == -1, error);
		waitpid(second, NULL, 0);
	}
	g_rmdir(place);
	g_print("glib starts programs\n");
	return 0;
}
