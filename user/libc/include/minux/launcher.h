/* Part of Minux's C library. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

/* Asks the launcher to start an installed program with a window, such as "netsurf". It gets
 * what its file of needs says, and nothing from this program. Fails with ENOSYS if nobody
 * gave this program a launcher, ENOENT if there is no such program, and else EAGAIN. */
int launch(const char *name);

#ifdef __cplusplus
}
#endif
