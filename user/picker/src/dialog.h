/* What the window shows and what someone does there. `main.rs` has the functions. */
#pragma once

#include <stdbool.h>

enum picker_text {
	PICKER_PROGRAM,
	PICKER_PLACE,
	PICKER_NAME,
	PICKER_MESSAGE,
	/* What the button on the right says. */
	PICKER_BUTTON,
};

enum picker_key {
	PICKER_BACKSPACE,
	PICKER_DELETE,
	PICKER_LEFT,
	PICKER_RIGHT,
	PICKER_HOME,
	PICKER_END,
};

/* What these return is only there until the next call. */
const char *picker_text(enum picker_text which);
const char *picker_item(int number, bool *is_directory);
int picker_items(void);
/* In the name, in bytes: where the cursor is, and where the selected text ends. */
int picker_cursor(void);
int picker_selected(void);
bool picker_is_at_top(void);
/* Whether it's about a file to open, not one to save in. */
bool picker_opens(void);
bool picker_asks_to_replace(void);

void picker_type(const char *text);
void picker_key(enum picker_key key);
void picker_go_up(void);
/* Returns whether that leads to another directory. */
bool picker_choose(int number);
/* Saves or opens, or says why not, or asks whether to replace a file. */
void picker_save(void);
void picker_cancel(void);
/* Answers other programs. */
void picker_look(void);
/* Whether nobody needs the window any more. */
bool picker_is_over(void);

/* Shows the window until it's over. Returns whether that worked. */
bool picker_show(void);
