/* `tls.h` on top of Mbed TLS, and what Mbed TLS needs from Minux. */

#include <errno.h>
#include <limits.h>
#include <netdb.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <time.h>
#include <tls.h>
#include <unistd.h>

#include <mbedtls/error.h>
#include <mbedtls/net_sockets.h>
#include <mbedtls/platform_time.h>
#include <mbedtls/ssl.h>
#include <mbedtls/x509_crt.h>
#include <psa/crypto.h>
#include <psa/crypto_driver_random.h>

#define MOZILLA "/usr/share/certificates/mozilla.pem"
#define MORE "/etc/certificates"

struct tls_config {
    uint32_t protocols;
};

struct tls {
    uint32_t protocols;
    int socket;
    int owns_socket;
    int is_connected;
    /* These move the bytes, if it isn't the socket. */
    tls_read_cb read;
    tls_write_cb write;
    void *argument;
    char *name;
    /* Nothing else comes. */
    int has_ended;
    /* The server didn't say so, it only closed the connection. */
    int was_cut;
    mbedtls_ssl_context ssl;
    mbedtls_ssl_config config;
    mbedtls_x509_crt trusted;
    char error[256];
};

int mbedtls_platform_get_entropy(psa_driver_get_entropy_flags_t flags,
                                 size_t *estimate_bits, unsigned char *output,
                                 size_t output_size) {
    if (flags != 0)
        return PSA_ERROR_NOT_SUPPORTED;
    for (size_t at = 0; at < output_size; at += 256) {
        size_t left = output_size - at;
        if (getentropy(output + at, left < 256 ? left : 256) < 0)
            return PSA_ERROR_INSUFFICIENT_ENTROPY;
    }
    *estimate_bits = 8 * output_size;
    return 0;
}

mbedtls_ms_time_t mbedtls_ms_time(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return now.tv_sec * 1000 + now.tv_nsec / 1000000;
}

struct tls_config *tls_config_new(void) {
    struct tls_config *config = calloc(1, sizeof *config);
    if (config)
        config->protocols = TLS_PROTOCOL_TLSv1_2 | TLS_PROTOCOL_TLSv1_3;
    return config;
}

void tls_config_free(struct tls_config *config) { free(config); }

const char *tls_config_error(struct tls_config *config) {
    return config ? "these protocols don't exist" : "out of memory";
}

int tls_config_parse_protocols(uint32_t *protocols, const char *text) {
    if (!strcmp(text, "tlsv1.3"))
        *protocols = TLS_PROTOCOL_TLSv1_3;
    else if (!strcmp(text, "tlsv1.2") || !strcmp(text, "secure") ||
             !strcmp(text, "default"))
        *protocols = TLS_PROTOCOL_TLSv1_2 | TLS_PROTOCOL_TLSv1_3;
    else
        return -1;
    return 0;
}

int tls_config_set_protocols(struct tls_config *config, uint32_t protocols) {
    if (!protocols || protocols & ~(TLS_PROTOCOL_TLSv1_2 | TLS_PROTOCOL_TLSv1_3))
        return -1;
    config->protocols = protocols;
    return 0;
}

const char *tls_error(struct tls *tls) {
    return tls ? tls->error : "out of memory";
}

/* Always returns -1. */
static int fail(struct tls *tls, const char *what) {
    snprintf(tls->error, sizeof tls->error, "%s", what);
    return -1;
}

static int fail_with(struct tls *tls, const char *what, int code) {
    char why[128];
    mbedtls_strerror(code, why, sizeof why);
    snprintf(tls->error, sizeof tls->error, "%s: %s", what, why);
    return -1;
}

struct tls *tls_client(void) {
    struct tls *tls = calloc(1, sizeof *tls);
    if (!tls)
        return NULL;
    tls->protocols = TLS_PROTOCOL_TLSv1_2 | TLS_PROTOCOL_TLSv1_3;
    tls->socket = -1;
    mbedtls_ssl_init(&tls->ssl);
    mbedtls_ssl_config_init(&tls->config);
    mbedtls_x509_crt_init(&tls->trusted);
    return tls;
}

int tls_configure(struct tls *tls, struct tls_config *config) {
    tls->protocols = config->protocols;
    return 0;
}

static int send_some(void *context, const unsigned char *from, size_t size) {
    ssize_t sent = send(((struct tls *)context)->socket, from, size, MSG_NOSIGNAL);
    if (sent >= 0)
        return sent;
    return errno == EAGAIN ? MBEDTLS_ERR_SSL_WANT_WRITE : MBEDTLS_ERR_NET_SEND_FAILED;
}

/* 0 is for a connection that the server closed, and not for one that broke. */
static int receive_some(void *context, unsigned char *to, size_t size) {
    ssize_t got = recv(((struct tls *)context)->socket, to, size, 0);
    if (got >= 0)
        return got;
    return errno == EAGAIN ? MBEDTLS_ERR_SSL_WANT_READ : MBEDTLS_ERR_NET_RECV_FAILED;
}

static int send_with(void *context, const unsigned char *from, size_t size) {
    struct tls *tls = context;
    ssize_t sent = tls->write(tls, from, size, tls->argument);
    if (sent >= 0)
        return sent;
    return sent == -1 ? MBEDTLS_ERR_NET_SEND_FAILED : MBEDTLS_ERR_SSL_WANT_WRITE;
}

static int receive_with(void *context, unsigned char *to, size_t size) {
    struct tls *tls = context;
    ssize_t got = tls->read(tls, to, size, tls->argument);
    if (got >= 0)
        return got;
    return got == -1 ? MBEDTLS_ERR_NET_RECV_FAILED : MBEDTLS_ERR_SSL_WANT_READ;
}

/* What to say if it has to wait, or 0 if it can just try again. */
static int must_wait(struct tls *tls, int result) {
    if (!tls->read)
        return 0;
    if (result == MBEDTLS_ERR_SSL_WANT_READ)
        return TLS_WANT_POLLIN;
    return result == MBEDTLS_ERR_SSL_WANT_WRITE ? TLS_WANT_POLLOUT : 0;
}

static int load_trusted(struct tls *tls) {
    /* A positive number is how many it left out. */
    int mozilla = mbedtls_x509_crt_parse_file(&tls->trusted, MOZILLA);
    int more = mbedtls_x509_crt_parse_path(&tls->trusted, MORE);
    if (tls->trusted.version != 0)
        return 0;
    return fail_with(tls, "there are no certificates to trust", mozilla < 0 ? mozilla : more);
}

/* Says why the server's certificate isn't good. */
static int fail_certificate(struct tls *tls, const char *name, uint32_t flags) {
    const char *why = "nobody trusted vouches for it";
    if (flags & MBEDTLS_X509_BADCERT_CN_MISMATCH)
        why = "it's for another name";
    else if (flags & MBEDTLS_X509_BADCERT_NOT_TRUSTED)
        ;
    else if (flags & MBEDTLS_X509_BADCERT_EXPIRED)
        why = "it's too old, or the date here is wrong";
    else if (flags & MBEDTLS_X509_BADCERT_FUTURE)
        why = "it isn't valid yet, or the date here is wrong";
    snprintf(tls->error, sizeof tls->error, "can't trust the certificate of %s: %s", name,
             why);
    return -1;
}

/* Everything before the first byte. */
static int prepare(struct tls *tls, const char *name) {
    int result;
    if (psa_crypto_init() != PSA_SUCCESS)
        return fail(tls, "this computer can't make random numbers");
    if (load_trusted(tls) < 0)
        return -1;
    free(tls->name);
    tls->name = strdup(name);
    if (!tls->name)
        return fail(tls, "out of memory");
    result = mbedtls_ssl_config_defaults(&tls->config, MBEDTLS_SSL_IS_CLIENT,
                                         MBEDTLS_SSL_TRANSPORT_STREAM,
                                         MBEDTLS_SSL_PRESET_DEFAULT);
    if (result)
        return fail_with(tls, "can't start", result);
    /* That's the default for clients, but everything depends on it. */
    mbedtls_ssl_conf_authmode(&tls->config, MBEDTLS_SSL_VERIFY_REQUIRED);
    mbedtls_ssl_conf_ca_chain(&tls->config, &tls->trusted, NULL);
    mbedtls_ssl_conf_min_tls_version(&tls->config, tls->protocols & TLS_PROTOCOL_TLSv1_2
                                                       ? MBEDTLS_SSL_VERSION_TLS1_2
                                                       : MBEDTLS_SSL_VERSION_TLS1_3);
    mbedtls_ssl_conf_max_tls_version(&tls->config, tls->protocols & TLS_PROTOCOL_TLSv1_3
                                                       ? MBEDTLS_SSL_VERSION_TLS1_3
                                                       : MBEDTLS_SSL_VERSION_TLS1_2);
    result = mbedtls_ssl_setup(&tls->ssl, &tls->config);
    if (!result)
        result = mbedtls_ssl_set_hostname(&tls->ssl, name);
    return result ? fail_with(tls, "can't start", result) : 0;
}

int tls_handshake(struct tls *tls) {
    int result;
    if (tls->is_connected)
        return 0;
    if (!tls->name)
        return fail(tls, "not connected");
    do {
        result = mbedtls_ssl_handshake(&tls->ssl);
        if (must_wait(tls, result))
            return must_wait(tls, result);
    } while (result == MBEDTLS_ERR_SSL_WANT_READ || result == MBEDTLS_ERR_SSL_WANT_WRITE);
    if (result) {
        uint32_t flags = mbedtls_ssl_get_verify_result(&tls->ssl);
        if (flags && flags != UINT32_MAX)
            return fail_certificate(tls, tls->name, flags);
        return fail_with(tls, "can't agree with the server", result);
    }
    tls->is_connected = 1;
    return 0;
}

int tls_connect_socket(struct tls *tls, int socket, const char *name) {
    tls->socket = socket;
    if (prepare(tls, name) < 0)
        return -1;
    mbedtls_ssl_set_bio(&tls->ssl, tls, send_some, receive_some, NULL);
    return tls_handshake(tls);
}

int tls_connect_cbs(struct tls *tls, tls_read_cb read, tls_write_cb write, void *argument,
                    const char *name) {
    if (!read || !write || !name)
        return fail(tls, "a server's name and two functions are needed");
    if (prepare(tls, name) < 0)
        return -1;
    tls->read = read;
    tls->write = write;
    tls->argument = argument;
    mbedtls_ssl_set_bio(&tls->ssl, tls, send_with, receive_with, NULL);
    return 0;
}

int tls_connect(struct tls *tls, const char *host, const char *port) {
    struct addrinfo hints = {.ai_socktype = SOCK_STREAM}, *all, *one;
    int result = getaddrinfo(host, port, &hints, &all);
    if (result)
        return fail(tls, gai_strerror(result));
    int found = -1;
    for (one = all; one && found < 0; one = one->ai_next) {
        found = socket(one->ai_family, one->ai_socktype, one->ai_protocol);
        if (found >= 0 && connect(found, one->ai_addr, one->ai_addrlen) < 0) {
            int why = errno;
            close(found);
            found = -1;
            errno = why;
        }
    }
    freeaddrinfo(all);
    if (found < 0)
        return fail(tls, strerror(errno));
    tls->owns_socket = 1;
    return tls_connect_socket(tls, found, host);
}

ssize_t tls_read(struct tls *tls, void *to, size_t size) {
    if (!tls->is_connected)
        return fail(tls, "not connected");
    if (tls->has_ended || !size)
        return 0;
    if (size > INT_MAX)
        size = INT_MAX;
    for (;;) {
        int got = mbedtls_ssl_read(&tls->ssl, to, size);
        if (got > 0)
            return got;
        if (got == MBEDTLS_ERR_SSL_PEER_CLOSE_NOTIFY) {
            tls->has_ended = 1;
            return 0;
        }
        /* Many servers do this, such as Google's. But someone else could have done it, to
           hide the rest, so `tls_close` tells. That's how LibreSSL does it. */
        if (got == 0 || got == MBEDTLS_ERR_SSL_CONN_EOF) {
            tls->has_ended = tls->was_cut = 1;
            return 0;
        }
        if (got == MBEDTLS_ERR_NET_RECV_FAILED)
            return fail(tls, "the connection broke");
        if (must_wait(tls, got))
            return must_wait(tls, got);
        if (got != MBEDTLS_ERR_SSL_WANT_READ && got != MBEDTLS_ERR_SSL_WANT_WRITE &&
            got != MBEDTLS_ERR_SSL_RECEIVED_NEW_SESSION_TICKET)
            return fail_with(tls, "can't receive", got);
    }
}

ssize_t tls_write(struct tls *tls, const void *from, size_t size) {
    size_t sent = 0;
    if (!tls->is_connected)
        return fail(tls, "not connected");
    while (sent < size) {
        int more = mbedtls_ssl_write(&tls->ssl, (const unsigned char *)from + sent,
                                     size - sent);
        if (more >= 0)
            sent += more;
        else if (must_wait(tls, more))
            return sent ? (ssize_t)sent : must_wait(tls, more);
        else if (more != MBEDTLS_ERR_SSL_WANT_READ && more != MBEDTLS_ERR_SSL_WANT_WRITE)
            return fail_with(tls, "can't send", more);
    }
    return sent;
}

int tls_close(struct tls *tls) {
    if (tls->is_connected)
        /* The server may be gone already, which is fine now. */
        mbedtls_ssl_close_notify(&tls->ssl);
    tls->is_connected = 0;
    if (tls->owns_socket)
        close(tls->socket);
    tls->owns_socket = 0;
    return tls->was_cut ? fail(tls, "EOF without close notify") : 0;
}

void tls_free(struct tls *tls) {
    if (!tls)
        return;
    tls_close(tls);
    mbedtls_ssl_free(&tls->ssl);
    mbedtls_ssl_config_free(&tls->config);
    mbedtls_x509_crt_free(&tls->trusted);
    free(tls->name);
    free(tls);
}
