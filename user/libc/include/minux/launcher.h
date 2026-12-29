/* Part of Minux's C library. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

/* Asks the launcher to start an installed program with a window, such as "netsurf". It gets
 * what its file of needs says, and nothing from this program. Fails with ENOSYS if nobody
 * gave this program a launcher, ENOENT if there is no such program, and else EAGAIN. */
int launch(const char *name);

/* The same with a file, which can be any that this program can open. The other program can
 * read it, and also change it if this one can and if its file of needs says so. Fails with
 * ENOTSUP if the program doesn't open files. */
int launch_with_file(const char *name, const char *path);

#ifdef __cplusplus
}
#endif
