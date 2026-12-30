/* What the window asks for. `main.rs` has the functions. */
#pragma once

#include <stdbool.h>

/* The users by number, from 0 on. A name is only there until the next call. */
int login_users(void);
const char *login_name(int user);
bool login_has_password(int user);

/* Whether the last login ended because the user's files couldn't be opened. */
bool login_lost_home(void);

enum login_answer {
	LOGIN_RIGHT,
	LOGIN_WRONG,
	LOGIN_FAILED,
	/* Even the right one doesn't count for a while. */
	LOGIN_TOO_OFTEN,
	/* The TPM has no key for the home. */
	LOGIN_NEEDS_RECOVERY,
};

/* Takes a moment. */
enum login_answer login_check(int user, const char *password);
/* How many seconds this user has to wait until a password counts again, or 0. */
int login_wait(int user);
/* Logs in the user whose password was right. Init ends this program then. */
void login_enter(void);
/* After that: how much of the user's home is encrypted by now, in percent, or -1 if that isn't
 * going on. */
int login_moves(void);
void login_turn_off(void);
/* The window is on the screen. */
void login_is_ready(void);

/* Shows the window. Only returns if that doesn't work. */
void login_show(void);
