/* Pango looks for fonts in a thread of its own. Not every program here can have threads, so
 * pangofc-fontmap.c gets these instead: the same jobs, done right away, or as soon as something
 * waits for them. */
#pragma once

#include <glib.h>

/* Only remembers what the thread would have done. */
GThread *minux_thread_new(const char *name, GThreadFunc work, void *queue);

/* Does the job too, unless Fontconfig isn't ready yet. */
void minux_queue_push(GAsyncQueue *queue, void *job, gboolean ready);

/* Ends the work when no jobs are left, where a thread would sleep. */
void *minux_queue_pop(GAsyncQueue *queue);

/* Does everything that was put off, which must include what is waited for. */
void minux_cond_wait(GCond *cond, GMutex *mutex);

#define g_thread_new minux_thread_new
#define g_thread_unref(thread) ((void)(thread))
#define g_async_queue_pop minux_queue_pop
#define g_async_queue_push(queue, job) \
    minux_queue_push(queue, job, fc_initialized == DEFAULT_CONFIG_INITIALIZED)
#define g_cond_wait minux_cond_wait
