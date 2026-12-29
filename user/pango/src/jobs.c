#include <glib.h>
#include <setjmp.h>

static GThreadFunc work;
/* The queues with jobs that were put off. */
static GSList *waiting;
static jmp_buf no_jobs;

static void run(GAsyncQueue *queue)
{
    if (!setjmp(no_jobs))
        work(queue);
}

GThread *minux_thread_new(const char *name, GThreadFunc function, void *queue)
{
    (void)name;
    (void)queue;
    work = function;
    return NULL;
}

void minux_queue_push(GAsyncQueue *queue, void *job, gboolean ready)
{
    g_async_queue_push(queue, job);
    if (ready)
        run(queue);
    else if (!g_slist_find(waiting, queue))
        waiting = g_slist_append(waiting, g_async_queue_ref(queue));
}

void *minux_queue_pop(GAsyncQueue *queue)
{
    void *job = g_async_queue_try_pop(queue);
    if (!job)
        longjmp(no_jobs, 1);
    return job;
}

void minux_cond_wait(GCond *cond, GMutex *mutex)
{
    (void)cond;
    /* Nobody else could ever wake us. */
    g_assert(waiting);
    g_mutex_unlock(mutex);
    while (waiting) {
        GAsyncQueue *queue = waiting->data;
        waiting = g_slist_delete_link(waiting, waiting);
        run(queue);
        g_async_queue_unref(queue);
    }
    g_mutex_lock(mutex);
}
