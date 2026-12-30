/* Part of Minux's C library. */
#pragma once

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* For the login screen, which the service for accounts does the work for. These functions fail
 * with EPERM in all other programs. They can be called from any thread. */

/* Writes the name of a user, by number from 0 on. Returns whether they need a password, or -1
 * with ENOENT after the last one, or ERANGE if there is no room for the name. */
int minux_login_user(int number, char *name, size_t size);

/* Whether this is the password of the user. Takes a moment. Returns 0, or -1 with EACCES if it
 * is wrong, and EAGAIN after too many wrong ones, when even the right one doesn't count for a
 * while. ENOKEY means that the TPM can't open the user's files, so the password has to be the
 * recovery key. */
int minux_login_check(const char *name, const char *password);

/* How many seconds this user has to wait until a password counts again. 0 also if only the TPM
 * takes none: that allows one every 10 minutes, and the recovery key at any time. */
int minux_login_wait(const char *name);

/* Logs in the user whose password was right. Init ends the calling program then. */
int minux_login_enter(void);

/* After that: how much of the user's home is encrypted by now, in percent. That goes on before
 * the desktop starts if the home wasn't encrypted yet, and can take some minutes. Returns -1 if
 * it isn't going on. */
int minux_login_moves(void);

/* Turns the computer off, or restarts it. */
int minux_login_turn_off(void);
int minux_login_reboot(void);

#ifdef __cplusplus
}
#endif
