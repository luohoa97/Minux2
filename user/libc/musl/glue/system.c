/* Functions that only need others from this library, and ones for things that Minux doesn't
   have. Those fail with the same errors as on a system that forbids them. */

#include "libc.h"
#include <arpa/inet.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <netdb.h>
#include <pthread.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/eventfd.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/statfs.h>
#include <sys/times.h>
#include <sys/uio.h>
#include <syslog.h>
#include <time.h>
#include <unistd.h>

static int refuse(int error) {
    errno = error;
    return -1;
}

/* Time. */

unsigned sleep(unsigned seconds) {
    nanosleep(&(struct timespec){seconds, 0}, 0);
    return 0;
}

int usleep(useconds_t microseconds) {
    return nanosleep(&(struct timespec){microseconds / 1000000, microseconds % 1000000 * 1000l},
                     0);
}

unsigned alarm(unsigned seconds) { return 0; }

clock_t clock(void) {
    static struct timespec first;
    struct timespec now;

    clock_gettime(CLOCK_MONOTONIC, &now);
    if (!first.tv_sec && !first.tv_nsec)
        first = now;
    return (now.tv_sec - first.tv_sec) * CLOCKS_PER_SEC + (now.tv_nsec - first.tv_nsec) / 1000;
}

clock_t times(struct tms *result) {
    struct timespec now;

    clock_gettime(CLOCK_MONOTONIC, &now);
    if (result)
        *result = (struct tms){.tms_utime = clock() / 10000};
    return now.tv_sec * 100 + now.tv_nsec / 10000000;
}

int timespec_get(struct timespec *now, int base) {
    return base == TIME_UTC && !clock_gettime(CLOCK_REALTIME, now) ? base : 0;
}

/* Memory. */

void *aligned_alloc(size_t alignment, size_t size) {
    void *result;
    int error = posix_memalign(&result, alignment < sizeof(void *) ? sizeof(void *) : alignment,
                               size);

    if (!error)
        return result;
    errno = error;
    return 0;
}
void *memalign(size_t alignment, size_t size) { return aligned_alloc(alignment, size); }

void *reallocarray(void *block, size_t count, size_t size) {
    size_t all;

    if (__builtin_mul_overflow(count, size, &all)) {
        errno = ENOMEM;
        return 0;
    }
    return realloc(block, all);
}

/* Random numbers. */

void arc4random_buf(void *to, size_t size) {
    char *next = to;

    while (size) {
        size_t now = size < 256 ? size : 256;
        /* Nobody checks for errors, so there can't be any. */
        if (getentropy(next, now))
            abort();
        next += now;
        size -= now;
    }
}

uint32_t arc4random(void) {
    uint32_t result;

    arc4random_buf(&result, sizeof result);
    return result;
}

uint32_t arc4random_uniform(uint32_t limit) {
    uint32_t result, least;

    if (limit < 2)
        return 0;
    /* Fewer than `limit` numbers don't count, so that the others are equally likely. */
    least = -limit % limit;
    do
        result = arc4random();
    while (result < least);
    return result % limit;
}

/* The end of the program. */

static void (*at_quick_exits[32])(void);
static int quick_exit_count;

int at_quick_exit(void (*function)(void)) {
    if (quick_exit_count == 32)
        return -1;
    at_quick_exits[quick_exit_count++] = function;
    return 0;
}

_Noreturn void quick_exit(int code) {
    while (quick_exit_count)
        at_quick_exits[--quick_exit_count]();
    _exit(code);
}

_Noreturn void _Exit(int code) { _exit(code); }

/* The environment. */

int putenv(char *text) {
    char *equals = strchr(text, '=');

    if (!equals)
        return unsetenv(text);
    char *name = strndup(text, equals - text);
    int result = name ? setenv(name, equals + 1, 1) : -1;
    free(name);
    return result;
}

int clearenv(void) {
    while (environ && *environ) {
        size_t length = strcspn(*environ, "=");
        char *name = strndup(*environ, length);
        int result = name ? unsetenv(name) : -1;
        free(name);
        if (result)
            return -1;
    }
    return 0;
}

/* Programs. */

enum { MAX_ARGUMENTS = 256 };

/* Moves the arguments up to the null into a list, which includes that. */
static int gather(char **list, const char *first, va_list *rest) {
    int count = 0;

    for (const char *next = first; next; next = va_arg(*rest, const char *)) {
        if (count == MAX_ARGUMENTS)
            return refuse(E2BIG);
        list[count++] = (char *)next;
    }
    list[count] = 0;
    return 0;
}

int execl(const char *path, const char *argument, ...) {
    char *list[MAX_ARGUMENTS + 1];
    va_list rest;

    va_start(rest, argument);
    int result = gather(list, argument, &rest);
    va_end(rest);
    return result ? result : execve(path, list, environ);
}

int execlp(const char *name, const char *argument, ...) {
    char *list[MAX_ARGUMENTS + 1];
    va_list rest;

    va_start(rest, argument);
    int result = gather(list, argument, &rest);
    va_end(rest);
    return result ? result : execvp(name, list);
}

int execle(const char *path, const char *argument, ...) {
    char *list[MAX_ARGUMENTS + 1];
    va_list rest;

    va_start(rest, argument);
    int result = gather(list, argument, &rest);
    char *const *environment = result ? 0 : va_arg(rest, char *const *);
    va_end(rest);
    return result ? result : execve(path, list, environment);
}

int nice(int step) { return 0; }
int getpriority(int kind, id_t who) { return 0; }
int setpriority(int kind, id_t who, int priority) { return 0; }
int getloadavg(double *to, int count) { return -1; }
pid_t getsid(pid_t process) { return 1; }

/* These two take times of every clock already. */
int pthread_mutex_clocklock(pthread_mutex_t *mutex, clockid_t clock, const struct timespec *end) {
    return pthread_mutex_timedlock(mutex, end);
}
int pthread_cond_clockwait(pthread_cond_t *condition, pthread_mutex_t *mutex, clockid_t clock,
                           const struct timespec *end) {
    return pthread_cond_timedwait(condition, mutex, end);
}

int pthread_cancel(pthread_t thread) { return ENOSYS; }

int pthread_setcancelstate(int state, int *old) {
    if (old)
        *old = PTHREAD_CANCEL_ENABLE;
    return 0;
}

/* There is one user, in one group. */

int setreuid(uid_t real, uid_t effective) { return 0; }
int setregid(gid_t real, gid_t effective) { return 0; }

int getgroups(int count, gid_t *groups) {
    if (count)
        groups[0] = getgid();
    return 1;
}

char *getlogin(void) { return getenv("USER"); }
int getlogin_r(char *to, size_t size) {
    const char *name = getlogin();
    if (!name)
        return ENXIO;
    if (size <= strlen(name))
        return ERANGE;
    strcpy(to, name);
    return 0;
}

/* Files. */

int dup3(int file, int number, int flags) {
    if (file == number)
        return refuse(EINVAL);
    int result = dup2(file, number);
    if (result >= 0 && flags & O_CLOEXEC)
        fcntl(result, F_SETFD, FD_CLOEXEC);
    return result;
}

int truncate(const char *path, off_t size) {
    int file = open(path, O_WRONLY);

    if (file < 0)
        return -1;
    int result = ftruncate(file, size), error = errno;
    close(file);
    errno = error;
    return result;
}

int fdatasync(int file) { return fsync(file); }
void sync(void) {}
int posix_fadvise(int file, off_t offset, off_t length, int advice) { return 0; }

ssize_t readv(int file, const struct iovec *pieces, int count) {
    ssize_t all = 0;

    for (int i = 0; i < count; i++) {
        if (!pieces[i].iov_len)
            continue;
        ssize_t got = read(file, pieces[i].iov_base, pieces[i].iov_len);
        if (got < 0)
            return all ? all : got;
        all += got;
        if ((size_t)got < pieces[i].iov_len)
            break;
    }
    return all;
}

int chown(const char *path, uid_t user, gid_t group) {
    return fchownat(AT_FDCWD, path, user, group, 0);
}
int lchown(const char *path, uid_t user, gid_t group) {
    return fchownat(AT_FDCWD, path, user, group, AT_SYMLINK_NOFOLLOW);
}
int mkfifo(const char *path, mode_t mode) { return refuse(EPERM); }
int mknod(const char *path, mode_t mode, dev_t device) {
    return mknodat(AT_FDCWD, path, mode, device);
}

int fstatfs(int file, struct statfs *result) { return statfs("/", result); }

int statvfs(const char *__restrict path, struct statvfs *__restrict result) {
    struct statfs from;

    if (statfs(path, &from))
        return -1;
    *result = (struct statvfs){
        .f_bsize = from.f_bsize,
        .f_frsize = from.f_bsize,
        .f_blocks = from.f_blocks,
        .f_bfree = from.f_bfree,
        .f_bavail = from.f_bavail,
        .f_namemax = NAME_MAX,
    };
    return 0;
}
int fstatvfs(int file, struct statvfs *result) { return statvfs("/", result); }

long fpathconf(int file, int name) {
    switch (name) {
    case _PC_LINK_MAX:
        return 1;
    case _PC_MAX_CANON:
    case _PC_MAX_INPUT:
        return 255;
    case _PC_NAME_MAX:
        return NAME_MAX;
    case _PC_PATH_MAX:
    case _PC_PIPE_BUF:
        return 4096;
    case _PC_CHOWN_RESTRICTED:
    case _PC_NO_TRUNC:
        return 1;
    case _PC_VDISABLE:
        return 0;
    }
    return refuse(EINVAL);
}
long pathconf(const char *path, int name) { return fpathconf(-1, name); }
int getdtablesize(void) { return sysconf(_SC_OPEN_MAX); }

/* Signals. */

int sigsuspend(const sigset_t *mask) {
    sigset_t old;

    sigprocmask(SIG_SETMASK, mask, &old);
    pause();
    sigprocmask(SIG_SETMASK, &old, 0);
    return refuse(EINTR);
}

void psignal(int number, const char *text) {
    fprintf(stderr, "%s%s%s\n", text ? text : "", text ? ": " : "", strsignal(number));
}

/* Nothing collects messages, so they go to the program's own errors. */

static int log_mask = 0xff;
static const char *log_name;

void openlog(const char *name, int options, int facility) { log_name = name; }
void closelog(void) {}
int setlogmask(int mask) {
    int old = log_mask;

    if (mask)
        log_mask = mask;
    return old;
}
void vsyslog(int priority, const char *format, va_list arguments) {
    if (!(log_mask & LOG_MASK(LOG_PRI(priority))))
        return;
    if (log_name)
        fprintf(stderr, "%s: ", log_name);
    vfprintf(stderr, format, arguments);
    fputc('\n', stderr);
}
void syslog(int priority, const char *format, ...) {
    va_list arguments;

    va_start(arguments, format);
    vsyslog(priority, format, arguments);
    va_end(arguments);
}

/* The network. */

int h_errno;

const char *hstrerror(int code) {
    return code == HOST_NOT_FOUND ? "Host not found"
           : code == TRY_AGAIN    ? "Try again"
           : code == NO_DATA      ? "Address not available"
                                  : "Non-recoverable error";
}
void herror(const char *text) {
    fprintf(stderr, "%s%s%s\n", text ? text : "", text ? ": " : "", hstrerror(h_errno));
}

struct hostent *gethostbyname(const char *name) {
    static struct in_addr address;
    static char *addresses[2], *none[1], own_name[256];
    static struct hostent result;
    struct addrinfo *found, hints = {.ai_family = AF_INET};
    int error = getaddrinfo(name, 0, &hints, &found);

    if (error) {
        h_errno = error == EAI_AGAIN ? TRY_AGAIN : HOST_NOT_FOUND;
        return 0;
    }
    address = ((struct sockaddr_in *)found->ai_addr)->sin_addr;
    freeaddrinfo(found);
    addresses[0] = (char *)&address;
    snprintf(own_name, sizeof own_name, "%s", name);
    result = (struct hostent){own_name, none, AF_INET, sizeof address, addresses};
    return &result;
}

int getnameinfo(const struct sockaddr *address, socklen_t length, char *host, socklen_t host_room,
                char *port, socklen_t port_room, int flags) {
    const struct sockaddr_in *from = (const void *)address;

    if (address->sa_family != AF_INET || length < sizeof *from)
        return EAI_FAMILY;
    if (flags & NI_NAMEREQD)
        return EAI_NONAME;
    if (host && host_room && !inet_ntop(AF_INET, &from->sin_addr, host, host_room))
        return EAI_OVERFLOW;
    if (port && port_room &&
        snprintf(port, port_room, "%d", ntohs(from->sin_port)) >= (int)port_room)
        return EAI_OVERFLOW;
    return 0;
}

struct servent *getservbyname(const char *name, const char *protocol) { return 0; }
struct servent *getservbyport(int port, const char *protocol) { return 0; }

int eventfd_read(int file, eventfd_t *value) {
    return read(file, value, sizeof *value) == sizeof *value ? 0 : -1;
}

int eventfd_write(int file, eventfd_t value) {
    return write(file, &value, sizeof value) == sizeof value ? 0 : -1;
}

/* For `err.h`. */
char *__progname = "program";
char *program_invocation_name = "program";
