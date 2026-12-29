/* Starting other programs, and pipes between them. */
#include "tests.h"

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <spawn.h>
#include <stdlib.h>
#include <sys/select.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

/* Starts a program with these files as 0 and 1, if they aren't negative. */
static pid_t start(int in, int out, char *const words[]) {
    posix_spawn_file_actions_t actions;
    posix_spawnattr_t attributes;
    posix_spawn_file_actions_init(&actions);
    posix_spawnattr_init(&attributes);
    posix_spawnattr_setflags(&attributes, POSIX_SPAWN_SETPGROUP);
    if (in >= 0)
        posix_spawn_file_actions_adddup2(&actions, in, 0);
    if (out >= 0)
        posix_spawn_file_actions_adddup2(&actions, out, 1);
    char path[100];
    snprintf(path, sizeof path, "/usr/bin/%s", words[0]);
    pid_t process = -1;
    int error = posix_spawn(&process, path, &actions, &attributes, words, environ);
    if (error != 0)
        printf("can't start %s: %s\n", words[0], strerror(error));
    CHECK(error == 0);
    posix_spawn_file_actions_destroy(&actions);
    posix_spawnattr_destroy(&attributes);
    return process;
}

#define START(in, out, ...) start(in, out, (char *const[]){__VA_ARGS__, NULL})

static void make_pipe(int ends[2]) {
    CHECK(pipe2(ends, O_CLOEXEC) == 0);
}

/* Waits for a program, and returns its exit code. */
static int result(pid_t process) {
    int status = -1;
    CHECK(waitpid(process, &status, 0) == process);
    CHECK(WIFEXITED(status));
    return WEXITSTATUS(status);
}

/* Reads everything there is. */
static size_t read_all(int file, char *to, size_t size) {
    size_t length = 0;
    ssize_t count;
    while ((count = read(file, to + length, size - 1 - length)) > 0)
        length += count;
    CHECK(count == 0);
    to[length] = 0;
    return length;
}

static void test_one(void) {
    int ends[2];
    char text[100];
    make_pipe(ends);
    pid_t process = START(-1, ends[1], "printf", "one\\ntwo\\n");
    close(ends[1]);
    read_all(ends[0], text, sizeof text);
    close(ends[0]);
    CHECK_TEXT("one\ntwo\n", "%s", text);
    CHECK(result(process) == 0);
    CHECK(result(START(-1, -1, "false")) == 1);
    CHECK(waitpid(-1, NULL, 0) == -1 && errno == ECHILD);
}

/* Much more than there is room for in a pipe, through three programs at once. */
static void test_many(void) {
    int first[2], second[2], third[2];
    char text[100];
    make_pipe(first);
    pid_t a = START(-1, first[1], "seq", "10000");
    close(first[1]);
    make_pipe(second);
    pid_t b = START(first[0], second[1], "tac");
    close(first[0]);
    close(second[1]);
    make_pipe(third);
    pid_t c = START(second[0], third[1], "sha256sum");
    close(second[0]);
    close(third[1]);
    read_all(third[0], text, sizeof text);
    close(third[0]);
    text[16] = 0;
    CHECK_TEXT("9f1a6ae59dadf290", "%s", text);
    CHECK(result(a) == 0 && result(b) == 0 && result(c) == 0);
}

/* The reader leaves early. */
static void test_early_end(void) {
    int first[2], second[2];
    char text[100];
    make_pipe(first);
    pid_t a = START(-1, first[1], "yes");
    close(first[1]);
    make_pipe(second);
    pid_t b = START(first[0], second[1], "head", "-n", "2");
    close(first[0]);
    close(second[1]);
    read_all(second[0], text, sizeof text);
    close(second[0]);
    CHECK_TEXT("y\ny\n", "%s", text);
    CHECK(result(b) == 0);
    int status;
    CHECK(waitpid(a, &status, 0) == a);
    CHECK(status != 0);
}

static volatile sig_atomic_t ended;

static void on_end(int number) {
    (void)number;
    ended++;
}

static void test_signals(void) {
    int status = 0;
    ended = 0;
    signal(SIGCHLD, on_end);
    pid_t process = START(-1, -1, "sleep", "100");
    CHECK(waitpid(process, &status, WNOHANG) == 0);
    CHECK(kill(process, 0) == 0);
    CHECK(getpgid(process) == process);
    CHECK(kill(-process, SIGTERM) == 0);
    CHECK(waitpid(process, &status, 0) == process);
    CHECK(WIFSIGNALED(status) && WTERMSIG(status) == SIGTERM);
    CHECK(kill(process, 0) == -1 && errno == ESRCH);
    for (int i = 0; i < 100 && ended == 0; i++)
        poll(NULL, 0, 10);
    CHECK(ended == 1);
    process = START(-1, -1, "true");
    for (int i = 0; i < 100 && ended == 1; i++)
        poll(NULL, 0, 10);
    CHECK(ended == 2);
    CHECK(result(process) == 0);
    signal(SIGCHLD, SIG_DFL);
}

static void test_files_and_waiting(void) {
    char text[100];
    int file = open("/var/tmp/programs", O_CREAT | O_TRUNC | O_WRONLY, 0600);
    CHECK(file >= 0);
    CHECK(write(file, "first\n", 6) == 6);
    CHECK(result(START(-1, file, "printf", "second\\n")) == 0);
    CHECK(write(file, "third\n", 6) == 6);
    close(file);
    file = open("/var/tmp/programs", O_RDONLY);
    int ends[2];
    make_pipe(ends);
    pid_t process = START(file, ends[1], "tail", "-n", "2");
    close(file);
    close(ends[1]);
    fd_set reads;
    FD_ZERO(&reads);
    FD_SET(ends[0], &reads);
    struct timeval limit = {10, 0};
    CHECK(select(ends[0] + 1, &reads, NULL, NULL, &limit) == 1);
    CHECK(FD_ISSET(ends[0], &reads));
    read_all(ends[0], text, sizeof text);
    CHECK_TEXT("second\nthird\n", "%s", text);
    CHECK(result(process) == 0);
    struct pollfd polled = {ends[0], POLLIN, 0};
    CHECK(poll(&polled, 1, 0) == 1 && polled.revents & POLLHUP);
    close(ends[0]);
    unlink("/var/tmp/programs");
}

static void test_failures(void) {
    pid_t process;
    char *words[] = {"nothing", NULL};
    CHECK(posix_spawn(&process, "/usr/bin/nothing", NULL, NULL, words, environ) == ENOENT);
    CHECK(posix_spawn(&process, "/usr", NULL, NULL, words, environ) == EACCES);
    signal(SIGPIPE, SIG_IGN);
    int ends[2];
    make_pipe(ends);
    CHECK(fcntl(ends[0], F_SETFL, O_NONBLOCK) == 0);
    char byte;
    CHECK(read(ends[0], &byte, 1) == -1 && errno == EAGAIN);
    close(ends[0]);
    CHECK(write(ends[1], "a", 1) == -1 && errno == EPIPE);
    close(ends[1]);
    signal(SIGPIPE, SIG_DFL);
}

int test_programs(void) {
    /* Again and again, so that everything must come back. */
    for (int i = 0; i < 5; i++) {
        test_one();
        test_early_end();
        test_signals();
        test_files_and_waiting();
        test_failures();
    }
    test_many();
    return failures;
}
