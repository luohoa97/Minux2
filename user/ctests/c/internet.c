/* Streams to other computers, and names. `xtask/internet` is the other side, so on Linux
 * most of this fails without it. */

#include "tests.h"

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <poll.h>
#include <sys/socket.h>
#include <tls.h>
#include <unistd.h>

#define LARGE 300000

/* Returns the code, and the first address if there is any. */
static int find(const char *name, const char *port, struct sockaddr_in *to) {
    struct addrinfo hints = {.ai_socktype = SOCK_STREAM}, *found = NULL;
    int code = getaddrinfo(name, port, &hints, &found);
    if (code == 0) {
        memcpy(to, found->ai_addr, sizeof *to);
        freeaddrinfo(found);
    }
    return code;
}

static void test_names(void) {
    struct sockaddr_in to = {0};
    char text[INET_ADDRSTRLEN];
    CHECK(find("example.com", "http", &to) == 0 && ntohs(to.sin_port) == 80);
    CHECK(strcmp(inet_ntop(AF_INET, &to.sin_addr, text, sizeof text), "93.184.216.34") == 0);
    CHECK(inet_ntop(AF_INET, &to.sin_addr, text, 5) == NULL && errno == ENOSPC);
    CHECK(find("10.1.2.3", "8080", &to) == 0 && ntohl(to.sin_addr.s_addr) == 0x0a010203);
    CHECK(find("nothing.example.com", "80", &to) == EAI_NONAME);
    CHECK(find("example.com", "eighty", &to) == EAI_SERVICE);
    CHECK(inet_pton(AF_INET, "1.2.3", &to.sin_addr) == 0);

    struct addrinfo *all, *info;
    int count = 0;
    CHECK(getaddrinfo("two.example.com", "80", NULL, &all) == 0);
    for (info = all; info; info = info->ai_next) {
        count += info->ai_socktype == SOCK_STREAM && info->ai_family == AF_INET;
    }
    CHECK(count == 2);
    freeaddrinfo(all);
}

static int ask(int file, const char *path) {
    char request[100];
    int length = snprintf(request, sizeof request,
                          "GET %s HTTP/1.1\r\nHost: example.com\r\n\r\n", path);
    return send(file, request, length, MSG_NOSIGNAL) == length;
}

/* Waits in `read`. */
static void test_page(void) {
    static char page[LARGE + 1000];
    struct sockaddr_in to;
    CHECK(find("example.com", "80", &to) == 0);
    int file = socket(AF_INET, SOCK_STREAM, 0);
    CHECK(read(file, page, 1) == -1 && errno == ENOTCONN);
    CHECK(connect(file, (struct sockaddr *)&to, sizeof to) == 0);
    CHECK(connect(file, (struct sockaddr *)&to, sizeof to) == -1 && errno == EISCONN);
    struct sockaddr_in peer;
    socklen_t length = sizeof peer;
    CHECK(getpeername(file, (struct sockaddr *)&peer, &length) == 0);
    CHECK(length == sizeof peer && peer.sin_addr.s_addr == to.sin_addr.s_addr);
    length = sizeof peer;
    CHECK(getsockname(file, (struct sockaddr *)&peer, &length) == 0);
    CHECK(length == sizeof peer && peer.sin_family == AF_INET);
    struct in_addr number;
    CHECK(inet_aton("10.0.2.3", &number) == 1 && number.s_addr == htonl(0x0a000203));
    CHECK(inet_aton("10.0.2.300", &number) == 0);
    CHECK(ask(file, "/large"));
    size_t count = 0;
    ssize_t more;
    while ((more = read(file, page + count, sizeof page - count)) > 0) {
        count += more;
    }
    CHECK(more == 0 && count > LARGE);
    int wrong = 0;
    for (int i = 0; i < LARGE; i++) {
        wrong += (unsigned char)page[count - LARGE + i] != i % 251;
    }
    CHECK(wrong == 0);
    CHECK(shutdown(file, SHUT_WR) == 0 && close(file) == 0);
}

/* Never waits, except in `poll`. */
static void test_impatient(void) {
    struct sockaddr_in to;
    char text[500] = {0};
    CHECK(find("example.com", "80", &to) == 0);
    int file = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, IPPROTO_TCP);
    CHECK(connect(file, (struct sockaddr *)&to, sizeof to) == -1 && errno == EINPROGRESS);
    struct pollfd polled = {file, POLLOUT, 0};
    CHECK(poll(&polled, 1, 5000) == 1 && polled.revents == POLLOUT);
    int error = -1;
    socklen_t length = sizeof error;
    CHECK(getsockopt(file, SOL_SOCKET, SO_ERROR, &error, &length) == 0 && error == 0);
    CHECK(recv(file, text, sizeof text, 0) == -1 && errno == EAGAIN);
    polled.events = POLLIN;
    CHECK(poll(&polled, 1, 30) == 0);
    CHECK(ask(file, "/"));
    size_t count = 0;
    /* What was only looked at is still there, and `poll` knows it. */
    CHECK(poll(&polled, 1, 5000) == 1 && recv(file, text, 1, MSG_PEEK) == 1 && text[0] == 'H');
    CHECK(poll(&polled, 1, 0) == 1 && recv(file, text, 4, MSG_PEEK) == 1);
    while (poll(&polled, 1, 5000) == 1) {
        ssize_t more = recv(file, text + count, sizeof text - 1 - count, 0);
        if (more <= 0) {
            CHECK(more == 0);
            break;
        }
        count += more;
    }
    CHECK(strncmp(text, "HTTP/", 5) == 0);
    CHECK(strstr(text, "\r\n\r\nHello from a tiny internet!\n") != NULL);
    close(file);
}

/* Returns what `tls_close` does, or -2 if reading fails before. */
static int read_safely(const char *path) {
    char text[1000] = {0};
    size_t count = 0;
    ssize_t more;
    struct tls *tls = tls_client();
    if (!tls || tls_connect(tls, "example.com", "443") < 0) {
        printf("%s\n", tls_error(tls));
        failures++;
        tls_free(tls);
        return -2;
    }
    snprintf(text, sizeof text, "GET %s HTTP/1.1\r\nHost: example.com\r\n\r\n", path);
    CHECK(tls_write(tls, text, strlen(text)) == (ssize_t)strlen(text));
    while ((more = tls_read(tls, text + count, sizeof text - 1 - count)) > 0) {
        count += more;
    }
    CHECK(count > 0);
    int result = -2;
    if (more == 0) {
        /* It stays that way. */
        CHECK(tls_read(tls, text, sizeof text) == 0);
        result = tls_close(tls);
        CHECK(result == 0 || strcmp(tls_error(tls), "EOF without close notify") == 0);
    }
    tls_free(tls);
    return result;
}

/* The same as with LibreSSL. */
static void test_ends(void) {
    CHECK(read_safely("/") == 0);
    CHECK(read_safely("/curt") == -1);
    CHECK(read_safely("/rude") == -2);
}

/* Init lets this program reach only public addresses. */
static void test_limits(void) {
    struct sockaddr_in to = {.sin_family = AF_INET, .sin_port = htons(80)};
    CHECK(inet_pton(AF_INET, "10.0.2.2", &to.sin_addr) == 1);
    int file = socket(AF_INET, SOCK_STREAM, 0);
    CHECK(connect(file, (struct sockaddr *)&to, sizeof to) == -1 && errno == EACCES);
    close(file);
    CHECK(find("private.example.com", "80", &to) != 0);
    CHECK(socket(AF_INET, SOCK_DGRAM, 0) == -1 && errno == EPROTONOSUPPORT);
}

int test_internet(void) {
    failures = 0;
    test_names();
    test_page();
    test_impatient();
    test_ends();
    test_limits();
    return failures;
}
