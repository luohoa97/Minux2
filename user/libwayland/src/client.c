/* The client half of libwayland, with one addition: when someone drags files to another window,
 * the program there gets them. On Linux, a list of paths is enough, because every program can
 * open every file of the user. Here, the program that they're dragged from also has to hand them
 * over.
 *
 * That's below all toolkits, so programs need no changes. They offer a `text/uri-list`, and this
 * adds an offer of its own, `FILES`, that no program ever sees:
 *
 * - The other program's half of this asks for it when the drop comes, before that program hears
 *   of the drop.
 * - This half then has its program write its list, gives the files in there to the picker, and
 *   answers with the key that it gets for them.
 *
 * Before the drop, or for the clipboard, the answer is empty. So a window that people only drag
 * something across gets no file. The compositor carries the key, and never has any rights. */

#include <errno.h>
#include <fcntl.h>
#include <minux/drops.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include "wayland-util.h"
#include "wayland-private.h"

static struct wl_closure *marshal(struct wl_object *sender, uint32_t opcode,
				  union wl_argument *args, const struct wl_message *message);
static void invoke(struct wl_closure *closure, uint32_t flags, struct wl_object *target,
		   uint32_t opcode, void *data);
static void dispatch(struct wl_closure *closure, wl_dispatcher_func_t dispatcher,
		     struct wl_object *target, uint32_t opcode);

#define wl_closure_marshal marshal
#define wl_closure_invoke invoke
#define wl_closure_dispatch dispatch
#include "../source/src/wayland-client.c"
#undef wl_closure_marshal
#undef wl_closure_invoke
#undef wl_closure_dispatch

#include "wayland-client-protocol.h"

#define FILES "application/x-minux-files"
#define LIST "text/uri-list"

/* How long a list can be, in bytes, and how many characters a key has. */
#define MAX_LIST (1 << 20)
#define KEY 64

/* How long the program with the drop waits for the other one, in milliseconds. */
#define ANSWER_WITHIN 2000

/* The numbers of events, which the generated headers don't have. */
enum { OFFER_OFFER = 0 };
enum { DEVICE_ENTER = 1, DEVICE_LEAVE = 2, DEVICE_DROP = 4 };
enum { SOURCE_SEND = 1, SOURCE_CANCELLED = 2, SOURCE_DROPPED = 3, SOURCE_FINISHED = 4 };

/* A source of this program with a list, or an offer of another one with `FILES`. */
struct known {
	struct known *next;
	struct wl_object *object;
	/* For a source: whether someone drags it now, and whether they let go. */
	bool is_dragged, is_dropped;
};

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static struct known *all;
/* The offer with `FILES` that is over a window of this program. */
static struct wl_object *over;

static bool
is(struct wl_object *object, const char *interface)
{
	return strcmp(object->interface->name, interface) == 0;
}

/* Call this only with the lock. */
static struct known *
find(struct wl_object *object)
{
	struct known *known = all;

	while (known && known->object != object)
		known = known->next;
	return known;
}

static void
learn(struct wl_object *object)
{
	struct known *known;

	pthread_mutex_lock(&lock);
	if (!find(object) && (known = calloc(1, sizeof *known))) {
		known->object = object;
		known->next = all;
		all = known;
	}
	pthread_mutex_unlock(&lock);
}

static void
forget(struct wl_object *object)
{
	pthread_mutex_lock(&lock);
	for (struct known **place = &all; *place; place = &(*place)->next) {
		if ((*place)->object == object) {
			struct known *known = *place;
			*place = known->next;
			free(known);
			break;
		}
	}
	if (over == object)
		over = NULL;
	pthread_mutex_unlock(&lock);
}

static void
set_state(struct wl_object *source, bool is_dragged, bool is_dropped)
{
	struct known *known;

	pthread_mutex_lock(&lock);
	if ((known = find(source))) {
		known->is_dragged = is_dragged;
		known->is_dropped = is_dropped;
	}
	pthread_mutex_unlock(&lock);
}

/* Offers `FILES` beside the list. The caller has the display's mutex. */
static void
offer_files(struct wl_object *source, const struct wl_message *message)
{
	struct wl_proxy *proxy = wl_container_of(source, proxy, object);
	union wl_argument argument = { .s = FILES };
	struct wl_closure *closure;

	closure = wl_closure_marshal(source, WL_DATA_SOURCE_OFFER, &argument, message);
	if (!closure)
		return;
	/* If that fails, so does what the program sends next. */
	if (wl_closure_send(closure, proxy->display->connection) == 0)
		learn(source);
	wl_closure_destroy(closure);
}

/* Every request goes through here. */
static struct wl_closure *
marshal(struct wl_object *sender, uint32_t opcode, union wl_argument *args,
	const struct wl_message *message)
{
	if (is(sender, "wl_data_source")) {
		if (opcode == WL_DATA_SOURCE_OFFER && args[0].s &&
		    strcmp(args[0].s, LIST) == 0 && minux_drops_work())
			offer_files(sender, message);
		else if (opcode == WL_DATA_SOURCE_DESTROY)
			forget(sender);
	} else if (is(sender, "wl_data_offer")) {
		if (opcode == WL_DATA_OFFER_DESTROY)
			forget(sender);
	} else if (is(sender, "wl_data_device")) {
		if (opcode == WL_DATA_DEVICE_START_DRAG && args[0].o)
			set_state(args[0].o, true, false);
	}
	return wl_closure_marshal(sender, opcode, args, message);
}

/* Reads until the other side closes the pipe. Returns the length, or -1 if there is more, or if
 * it takes longer than `limit` milliseconds. */
static ssize_t
read_all(int from, char *to, size_t size, int limit)
{
	struct timespec now;
	size_t length = 0;
	int64_t end;

	clock_gettime(CLOCK_MONOTONIC, &now);
	end = now.tv_sec * 1000 + now.tv_nsec / 1000000 + limit;
	for (;;) {
		struct pollfd wait = { .fd = from, .events = POLLIN };
		int64_t left;
		ssize_t count;

		clock_gettime(CLOCK_MONOTONIC, &now);
		left = end - (now.tv_sec * 1000 + now.tv_nsec / 1000000);
		if (left <= 0 || length == size)
			return -1;
		if (poll(&wait, 1, left) <= 0)
			continue;
		count = read(from, to + length, size - length);
		if (count < 0 && errno != EINTR && errno != EAGAIN)
			return -1;
		if (count == 0)
			return length;
		if (count > 0)
			length += count;
	}
}

struct answer {
	/* Where the program writes its list, and where the key goes. */
	int from, to;
};

/* A thread, because some programs only write their list later, from their event loop. */
static void *
give(void *data)
{
	struct answer answer = *(struct answer *)data;
	char *list = malloc(MAX_LIST);
	char key[KEY];
	sigset_t pipe;
	ssize_t length;

	free(data);
	/* The other program may be gone. */
	sigemptyset(&pipe);
	sigaddset(&pipe, SIGPIPE);
	pthread_sigmask(SIG_BLOCK, &pipe, NULL);
	if (list) {
		length = read_all(answer.from, list, MAX_LIST, ANSWER_WITHIN);
		/* It's far less than what fits into a pipe. */
		if (length > 0 && minux_drops_give(list, length, key) == 0 &&
		    write(answer.to, key, KEY) != KEY)
			wl_log("the files for the other window don't get there\n");
	}
	free(list);
	close(answer.from);
	close(answer.to);
	return NULL;
}

/* Another program asks for the files. Turns that into the question for the list, which this
 * program knows. Returns false if it gets nothing, and then this program doesn't hear of it. */
static bool
answer(struct wl_object *source, union wl_argument *args)
{
	struct answer *answer = NULL;
	struct known *known;
	pthread_t thread;
	bool is_dropped;
	int ends[2];

	pthread_mutex_lock(&lock);
	known = find(source);
	is_dropped = known && known->is_dropped;
	pthread_mutex_unlock(&lock);
	if (!is_dropped || pipe2(ends, O_CLOEXEC) != 0)
		goto nothing;
	answer = malloc(sizeof *answer);
	if (!answer)
		goto no_thread;
	*answer = (struct answer){ .from = ends[0], .to = args[1].h };
	if (pthread_create(&thread, NULL, give, answer) != 0)
		goto no_thread;
	pthread_detach(thread);
	args[0].s = LIST;
	args[1].h = ends[1];
	return true;

no_thread:
	free(answer);
	close(ends[0]);
	close(ends[1]);
nothing:
	close(args[1].h);
	args[1].h = -1;
	return false;
}

/* Someone dropped something on a window of this program. Gets the files before the program hears
 * of it, because it looks for them then. */
static void
receive(void)
{
	struct wl_proxy *offer = NULL;
	char key[KEY + 1];
	ssize_t length;
	int ends[2];

	pthread_mutex_lock(&lock);
	if (over)
		offer = wl_container_of(over, offer, object);
	for (struct known *known = all; known; known = known->next) {
		/* This program dragged it itself, and couldn't answer while it waits. */
		if (known->is_dragged)
			offer = NULL;
	}
	pthread_mutex_unlock(&lock);
	if (!offer || !minux_drops_work() || pipe2(ends, O_CLOEXEC) != 0)
		return;
	wl_data_offer_receive((struct wl_data_offer *)offer, FILES, ends[1]);
	close(ends[1]);
	wl_display_flush(offer->display);
	length = read_all(ends[0], key, sizeof key, ANSWER_WITHIN);
	close(ends[0]);
	if (length == KEY)
		minux_drops_receive(key, length);
}

/* Every event goes through here. Returns whether the program hears of it. */
static bool
look_at(struct wl_closure *closure, struct wl_object *target, uint32_t opcode)
{
	union wl_argument *args = closure->args;

	/* Also for the clipboard, and for programs that watch it. */
	if (opcode == OFFER_OFFER && strcmp(closure->message->name, "offer") == 0 &&
	    strcmp(closure->message->signature, "s") == 0 && strcmp(args[0].s, FILES) == 0) {
		if (is(target, "wl_data_offer"))
			learn(target);
		return false;
	}
	if (is(target, "wl_data_source")) {
		if (opcode == SOURCE_SEND && strcmp(args[0].s, FILES) == 0)
			return answer(target, args);
		if (opcode == SOURCE_DROPPED)
			set_state(target, true, true);
		else if (opcode == SOURCE_CANCELLED || opcode == SOURCE_FINISHED)
			set_state(target, false, false);
	} else if (is(target, "wl_data_device")) {
		if (opcode == DEVICE_ENTER || opcode == DEVICE_LEAVE) {
			pthread_mutex_lock(&lock);
			over = opcode == DEVICE_ENTER && args[4].o && find(args[4].o) ?
			       args[4].o : NULL;
			pthread_mutex_unlock(&lock);
		} else if (opcode == DEVICE_DROP) {
			receive();
		}
	}
	return true;
}

static void
invoke(struct wl_closure *closure, uint32_t flags, struct wl_object *target, uint32_t opcode,
       void *data)
{
	if (look_at(closure, target, opcode))
		wl_closure_invoke(closure, flags, target, opcode, data);
}

static void
dispatch(struct wl_closure *closure, wl_dispatcher_func_t dispatcher, struct wl_object *target,
	 uint32_t opcode)
{
	if (look_at(closure, target, opcode))
		wl_closure_dispatch(closure, dispatcher, target, opcode);
}
