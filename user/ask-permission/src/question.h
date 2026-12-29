/* What the window asks and what someone answers. `main.rs` has the functions. */
#pragma once

#include <stdbool.h>

enum prompt_text {
	PROMPT_TITLE,
	PROMPT_ORIGIN,
	/* Empty if there is nothing to warn of. */
	PROMPT_WARNING,
	/* From here on, one for each thing that the program wants, and then NULL. */
	PROMPT_WANTS,
};

enum prompt_answer {
	PROMPT_DENY,
	PROMPT_ALLOW,
	/* Not now: the same question comes again. */
	PROMPT_LATER,
};

enum prompt_check {
	PROMPT_RIGHT,
	PROMPT_WRONG,
	/* Even the right one doesn't count for a while. */
	PROMPT_TOO_OFTEN,
	PROMPT_FAILED,
};

/* Whether the user has to type their password to allow this. */
bool prompt_needs_password(void);
/* Whether it's the user who allows this. Comes before PROMPT_ALLOW, and can take a moment.
 * Without a need for a password, it's empty. */
enum prompt_check prompt_check(const char *password);
/* What this returns is only there until the next call. */
const char *prompt_text(int which);
void prompt_answer(enum prompt_answer answer);
/* Answers other programs. */
void prompt_look(void);
/* Whether nobody waits for this answer any more. */
bool prompt_is_over(void);

/* Shows the question until it's over. Returns whether that worked. */
bool prompt_show(void);
