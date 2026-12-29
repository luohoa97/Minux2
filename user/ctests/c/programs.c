/* Starting other programs, and pipes between them. */
#include "tests.h"

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <spawn.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <sys/stat.h>
#include <sys/resource.h>
#include <sys/select.h>
#include <sys/times.h>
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

static long microseconds(struct timeval time) {
    return time.tv_sec * 1000000 + time.tv_usec;
}

/* Programs only use time while a CPU works for them. */
static void test_cpu_time(void) {
    struct timespec pause = {.tv_nsec = 500000000};
    clock_t before = clock();
    nanosleep(&pause, NULL);
    CHECK(clock() - before < 250000);
    before = clock();
    while (clock() - before < 200000) {
    }
    struct rusage own, one, all;
    CHECK(getrusage(RUSAGE_SELF, &own) == 0);
    CHECK(microseconds(own.ru_utime) >= 200000);

    CHECK(getrusage(RUSAGE_CHILDREN, &all) == 0);
    long sum = microseconds(all.ru_utime);
    pid_t process = START(-1, -1, "sleep", "1");
    int status = -1;
    CHECK(wait4(process, &status, 0, &one) == process && status == 0);
    long used = microseconds(one.ru_utime);
    CHECK(used > 0 && used < 700000);
    CHECK(getrusage(RUSAGE_CHILDREN, &all) == 0);
    CHECK(microseconds(all.ru_utime) == sum + used);
    struct tms times_used;
    CHECK(times(&times_used) > 0 && times_used.tms_utime >= 20);
    CHECK(times_used.tms_cutime == (sum + used) / 10000);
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

/* Copies a program to where downloads could be. */
static void copy(const char *from, const char *to) {
    static char buffer[65536];
    int in = open(from, O_RDONLY), out = open(to, O_CREAT | O_TRUNC | O_WRONLY, 0644);
    CHECK(in >= 0 && out >= 0);
    ssize_t count;
    while ((count = read(in, buffer, sizeof buffer)) > 0)
        CHECK(write(out, buffer, count) == count);
    CHECK(count == 0 && close(in) == 0 && close(out) == 0);
}

static void put(const char *path, const char *text) {
    int file = open(path, O_CREAT | O_TRUNC | O_WRONLY, 0644);
    CHECK(file >= 0 && write(file, text, strlen(text)) == (ssize_t)strlen(text));
    CHECK(close(file) == 0);
}

/* Starts a path, and returns the exit code and what it wrote. */
static int run(char *text, size_t size, char *const words[]) {
    int ends[2];
    make_pipe(ends);
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_adddup2(&actions, ends[1], 1);
    posix_spawn_file_actions_adddup2(&actions, ends[1], 2);
    pid_t process;
    int error = posix_spawn(&process, words[0], &actions, NULL, words, environ);
    posix_spawn_file_actions_destroy(&actions);
    close(ends[1]);
    CHECK(error == 0);
    if (error != 0) {
        close(ends[0]);
        return -error;
    }
    read_all(ends[0], text, size);
    close(ends[0]);
    return result(process);
}

#define RUN(text, ...) run(text, sizeof text, (char *const[]){__VA_ARGS__, NULL})

/* Programs that didn't come with the system run, and get no files, whatever they are
   called and whatever is beside them. */
static void test_downloads(void) {
    char text[300];
    CHECK(chdir("/var/tmp") == 0);
    put("secret", "private\n");
    put("cat.needs", "console\nmemory 1024\ndirectory\narguments cat: read\n");
    copy("/usr/bin/cat", "cat");
    /* The mode has no say in this. */
    CHECK(chmod("cat", 0) == 0);
    CHECK(RUN(text, "/usr/bin/cat", "secret") == 0);
    CHECK_TEXT("private\n", "%s", text);
    CHECK(RUN(text, "./cat", "secret") == 1 && !strstr(text, "private"));
    CHECK(strstr(text, "No such file") != NULL);
    CHECK(RUN(text, "/usr/bin/../../var/tmp/cat", "/var/tmp/secret") == 1);
    /* It's a program like any other apart from that, also for what's open. */
    int file = open("secret", O_RDONLY), ends[2];
    make_pipe(ends);
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_adddup2(&actions, file, 0);
    posix_spawn_file_actions_adddup2(&actions, ends[1], 1);
    pid_t process;
    char *words[] = {"./cat", NULL};
    CHECK(posix_spawn(&process, "./cat", &actions, NULL, words, environ) == 0);
    posix_spawn_file_actions_destroy(&actions);
    close(file);
    close(ends[1]);
    read_all(ends[0], text, sizeof text);
    close(ends[0]);
    CHECK(result(process) == 0);
    CHECK_TEXT("private\n", "%s", text);

    /* A script reaches itself, and nothing else through the program that it names. */
    put("script", "#!/usr/bin/cat\nhello\n");
    CHECK(RUN(text, "./script") == 0);
    CHECK_TEXT("#!/usr/bin/cat\nhello\n", "%s", text);
    CHECK(RUN(text, "./script", "secret") == 1 && !strstr(text, "private"));
    put("script", "#!/usr/bin/cat /var/tmp/secret\n");
    CHECK(RUN(text, "./script") == 1 && !strstr(text, "private"));
    CHECK(strstr(text, "No such file") != NULL);
    put("script", "#!/usr/bin/rm\n");
    CHECK(RUN(text, "./script", "secret") == 1 && access("secret", F_OK) == 0);
    CHECK(access("script", F_OK) == 0);
    put("second", "#!/var/tmp/script\n");
    CHECK(RUN(text, "./second") == 1 && access("second", F_OK) == 0);

    /* What isn't a program, or takes too much memory. */
    CHECK(posix_spawn(&process, "./secret", NULL, NULL, words, environ) == ENOEXEC);
    file = open("secret", O_WRONLY);
    CHECK(ftruncate(file, 1 << 30) == 0 && close(file) == 0);
    CHECK(posix_spawn(&process, "./secret", NULL, NULL, words, environ) == ENOMEM);
    CHECK(unlink("secret") == 0 && unlink("cat.needs") == 0 && unlink("cat") == 0);
    CHECK(unlink("script") == 0 && unlink("second") == 0 && chdir("/") == 0);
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
    test_cpu_time();
    test_many();
    test_downloads();
    return failures;
}
