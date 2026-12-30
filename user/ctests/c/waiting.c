/* Waiting for many things at once, and the things to wait for. */

#ifdef __linux__
#define _GNU_SOURCE
#endif
#include "tests.h"

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/timerfd.h>
#include <time.h>
#include <unistd.h>

static long now(void) {
    struct timespec time;
    clock_gettime(CLOCK_MONOTONIC, &time);
    return time.tv_sec * 1000 + time.tv_nsec / 1000000;
}

static int is_ready(int file) {
    struct pollfd polled = {file, POLLIN | POLLOUT, 0};
    return poll(&polled, 1, 0) < 0 ? -1 : polled.revents;
}

static void test_counter(void) {
    uint64_t number = 5;
    int counter = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
    CHECK(read(counter, &number, 8) == -1 && errno == EAGAIN && is_ready(counter) == POLLOUT);
    CHECK(write(counter, &number, 8) == 8 && write(counter, &number, 8) == 8);
    CHECK(is_ready(counter) == (POLLIN | POLLOUT));
    CHECK(read(counter, &number, 8) == 8 && number == 10 && is_ready(counter) == POLLOUT);
    CHECK(read(counter, &number, 4) == -1 && errno == EINVAL);
    CHECK(close(counter) == 0 && is_ready(counter) == POLLNVAL);
    counter = eventfd(2, EFD_SEMAPHORE);
    CHECK(read(counter, &number, 8) == 8 && number == 1);
    CHECK(read(counter, &number, 8) == 8 && number == 1 && is_ready(counter) == POLLOUT);
    close(counter);
}

static void test_timers(void) {
    int poller = epoll_create1(EPOLL_CLOEXEC);
    int slow = timerfd_create(CLOCK_MONOTONIC, TFD_CLOEXEC | TFD_NONBLOCK);
    int fast = timerfd_create(CLOCK_MONOTONIC, TFD_CLOEXEC);
    struct epoll_event event = {EPOLLIN, {.u64 = 1ul << 40 | 7}}, events[4];
    CHECK(epoll_ctl(poller, EPOLL_CTL_ADD, slow, &event) == 0);
    CHECK(epoll_ctl(poller, EPOLL_CTL_ADD, slow, &event) == -1 && errno == EEXIST);
    event.data.u64 = 8;
    CHECK(epoll_ctl(poller, EPOLL_CTL_MOD, fast, &event) == -1 && errno == ENOENT);
    CHECK(epoll_ctl(poller, EPOLL_CTL_ADD, fast, &event) == 0);

    long start = now();
    CHECK(epoll_wait(poller, events, 4, 30) == 0 && now() - start >= 29);
    struct itimerspec time = {{0, 0}, {0, 80000000}};
    CHECK(timerfd_settime(slow, 0, &time, NULL) == 0);
    /* An absolute time, and again and again. */
    clock_gettime(CLOCK_MONOTONIC, &time.it_value);
    time.it_value.tv_nsec += 20000000;
    if (time.it_value.tv_nsec >= 1000000000) {
        time.it_value.tv_nsec -= 1000000000;
        time.it_value.tv_sec++;
    }
    time.it_interval.tv_nsec = 20000000;
    start = now();
    CHECK(timerfd_settime(fast, TFD_TIMER_ABSTIME, &time, NULL) == 0);
    CHECK(epoll_wait(poller, events, 4, -1) == 1 && events[0].data.u64 == 8);
    CHECK(events[0].events == EPOLLIN && now() - start >= 18);
    uint64_t times = 0;
    CHECK(read(fast, &times, 8) == 8 && times >= 1);
    /* This one waits by itself. */
    CHECK(read(fast, &times, 8) == 8 && times >= 1 && now() - start >= 38);
    CHECK(read(slow, &times, 8) == -1 && errno == EAGAIN);
    /* Closing it is enough to get rid of it. */
    CHECK(close(fast) == 0);
    CHECK(epoll_wait(poller, events, 1, 2000) == 1 && events[0].data.u64 == (1ul << 40 | 7));
    CHECK(now() - start >= 78 && now() - start < 2000);
    /* It stays ready until someone reads it. */
    CHECK(epoll_wait(poller, events, 4, 0) == 1 && read(slow, &times, 8) == 8 && times == 1);
    CHECK(epoll_wait(poller, events, 4, 0) == 0);
    CHECK(epoll_ctl(poller, EPOLL_CTL_DEL, slow, NULL) == 0);
    close(slow);
    close(poller);
}

static ssize_t transfer(int socket, void *bytes, size_t size, int *file, int sends) {
    union {
        struct cmsghdr header;
        char space[CMSG_SPACE(sizeof(int))];
    } control;
    struct iovec pieces[2] = {{bytes, size / 2}, {(char *)bytes + size / 2, size - size / 2}};
    struct msghdr message = {.msg_iov = pieces, .msg_iovlen = 2};
    if (file) {
        message.msg_control = &control;
        message.msg_controllen = sizeof control;
    }
    if (sends) {
        if (file) {
            control.header.cmsg_level = SOL_SOCKET;
            control.header.cmsg_type = SCM_RIGHTS;
            control.header.cmsg_len = CMSG_LEN(sizeof(int));
            memcpy(CMSG_DATA(&control.header), file, sizeof(int));
        }
        return sendmsg(socket, &message, MSG_DONTWAIT | MSG_NOSIGNAL);
    }
    ssize_t count = recvmsg(socket, &message, MSG_DONTWAIT | MSG_CMSG_CLOEXEC);
    if (file) {
        struct cmsghdr *first = count < 0 ? NULL : CMSG_FIRSTHDR(&message);
        *file = -1;
        if (first) {
            CHECK(first->cmsg_len == CMSG_LEN(sizeof(int)) && !CMSG_NXTHDR(&message, first));
            memcpy(file, CMSG_DATA(first), sizeof(int));
        }
    }
    return count;
}

static void test_sockets(void) {
    int ends[2], file;
    char text[16] = "";
    CHECK(socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, ends) == 0);
    CHECK(is_ready(ends[0]) == POLLOUT);
    CHECK(transfer(ends[0], text, 10, NULL, 0) == -1 && errno == EAGAIN);
    CHECK(write(ends[0], "hello", 5) == 5 && write(ends[0], " you", 4) == 4);
    CHECK(is_ready(ends[1]) == (POLLIN | POLLOUT) && is_ready(ends[0]) == POLLOUT);
    int waiting = -1;
    CHECK(ioctl(ends[1], FIONREAD, &waiting) == 0 && waiting == 9);
    CHECK(ioctl(ends[0], FIONREAD, &waiting) == 0 && waiting == 0);
    /* Looking takes nothing away. */
    CHECK(recv(ends[0], text, 1, MSG_PEEK | MSG_DONTWAIT) == -1 && errno == EAGAIN);
    CHECK(recv(ends[1], text, 1, MSG_PEEK) == 1 && text[0] == 'h');
    CHECK(recv(ends[1], text, sizeof text, MSG_PEEK) == 9 && memcmp(text, "hello you", 9) == 0);
    CHECK(transfer(ends[1], text, 7, NULL, 0) == 7 && memcmp(text, "hello y", 7) == 0);
    CHECK(read(ends[1], text, sizeof text) == 2 && memcmp(text, "ou", 2) == 0);

    /* Memory goes along with the bytes it was sent with, and not with earlier ones. */
    int memory = memfd_create("test", MFD_CLOEXEC);
    CHECK(ftruncate(memory, 10000) == 0);
    char *mine = mmap(NULL, 10000, PROT_READ | PROT_WRITE, MAP_SHARED, memory, 0);
    CHECK(mine != MAP_FAILED && mine[9999] == 0);
    CHECK(write(ends[1], "first", 5) == 5);
    CHECK(transfer(ends[1], "second", 6, &memory, 1) == 6);
    CHECK(close(memory) == 0);
    CHECK(transfer(ends[0], text, 5, &file, 0) == 5 && file == -1);
    CHECK(transfer(ends[0], text, 16, &file, 0) == 6 && file >= 0);
    struct stat about;
    CHECK(fstat(file, &about) == 0 && about.st_size == 10000 && S_ISREG(about.st_mode));
    char *theirs = mmap(NULL, 10000, PROT_READ, MAP_SHARED, file, 0);
    strcpy(mine + 5000, "shared");
    CHECK(theirs != MAP_FAILED && strcmp(theirs + 5000, "shared") == 0);
    CHECK(pread(file, text, 6, 5000) == 6 && memcmp(text, "shared", 6) == 0);
    CHECK(munmap(mine, 10000) == 0 && close(file) == 0);
    /* The other one still has it. */
    CHECK(strcmp(theirs + 5000, "shared") == 0 && munmap(theirs, 10000) == 0);

    /* It's full at some point, and then has room again. */
    static char many[70000];
    size_t sent = 0;
    ssize_t count;
    while ((count = transfer(ends[0], many, sizeof many, NULL, 1)) > 0)
        sent += count;
    CHECK(count == -1 && errno == EAGAIN && sent > 100000 && is_ready(ends[0]) == 0);
    while (sent > 0 && (count = read(ends[1], many, sizeof many)) > 0)
        sent -= count;
    CHECK(sent == 0 && is_ready(ends[0]) == POLLOUT);

    /* Each direction can end by itself, and what was sent before still arrives. */
    int others[2];
    CHECK(socketpair(AF_UNIX, SOCK_STREAM, 0, others) == 0);
    CHECK(write(others[0], "end", 3) == 3 && shutdown(others[0], SHUT_WR) == 0);
    CHECK(transfer(others[0], text, 1, NULL, 1) == -1 && errno == EPIPE);
    CHECK(read(others[1], text, sizeof text) == 3 && read(others[1], text, sizeof text) == 0);
    CHECK(write(others[1], "back", 4) == 4 && read(others[0], text, sizeof text) == 4);
    CHECK(shutdown(others[1], SHUT_WR) == 0 && (is_ready(others[0]) & POLLHUP));
    close(others[0]);
    close(others[1]);

    /* What was sent is still there when the other end closes. */
    CHECK(write(ends[0], "bye", 3) == 3 && close(ends[0]) == 0);
    CHECK(is_ready(ends[1]) & POLLHUP);
    CHECK(read(ends[1], text, sizeof text) == 3 && read(ends[1], text, sizeof text) == 0);
    CHECK(recv(ends[1], text, 1, MSG_PEEK) == 0);
    CHECK(transfer(ends[1], text, 4, NULL, 1) == -1 && errno == EPIPE);
    close(ends[1]);
}

/* A program can have many things open, and more if it asks for that. */
static void test_many(void) {
    struct rlimit limit;
    CHECK(getrlimit(RLIMIT_NOFILE, &limit) == 0 && limit.rlim_max >= 4096);
    limit.rlim_cur = 600;
    CHECK(setrlimit(RLIMIT_NOFILE, &limit) == 0 && sysconf(_SC_OPEN_MAX) == 600);
    int first = eventfd(1, 0), last = first;
    for (int next; (next = dup(first)) >= 0;)
        last = next;
    CHECK(errno == EMFILE && last == 599 && dup2(first, 600) == -1 && errno == EBADF);
    limit.rlim_cur = 4096;
    CHECK(setrlimit(RLIMIT_NOFILE, &limit) == 0);
    CHECK(dup(first) == 600 && dup2(first, 4095) == 4095 && is_ready(4095) == (POLLIN | POLLOUT));
    CHECK(dup2(first, 4096) == -1 && errno == EBADF);
    close(4095);
    for (int file = 600; file >= first; file--)
        CHECK(close(file) == 0);
    CHECK(dup(0) == first && close(first) == 0);
}

/* Text in memory, and changing the environment. */
static void test_text(void) {
    char *text = NULL;
    size_t length = 1;
    FILE *stream = open_memstream(&text, &length);
    CHECK(stream && fprintf(stream, "%d and ", 12) == 7 && fflush(stream) == 0);
    CHECK(length == 7 && strcmp(text, "12 and ") == 0);
    for (int i = 0; i < 5000; i++)
        fputc('a' + i % 26, stream);
    CHECK(fclose(stream) == 0 && length == 5007 && strlen(text) == 5007 && text[7 + 27] == 'b');
    free(text);

    CHECK(setenv("MINE", "one", 0) == 0 && setenv("MINE", "two", 0) == 0);
    CHECK(strcmp(getenv("MINE"), "one") == 0);
    CHECK(setenv("OTHER", "", 1) == 0 && setenv("MINE", "two", 1) == 0);
    CHECK(strcmp(getenv("MINE"), "two") == 0 && strcmp(getenv("OTHER"), "") == 0);
    CHECK(unsetenv("MINE") == 0 && !getenv("MINE") && getenv("OTHER"));
    CHECK(unsetenv("MINE") == 0 && setenv("a=b", "c", 1) == -1 && errno == EINVAL);
}

int test_waiting(void) {
    test_text();
    test_counter();
    test_timers();
    test_sockets();
    test_many();
    return failures;
}
