/* The part of libtls, from LibreSSL, that a simple client needs, on top of Mbed TLS.
   https://man.openbsd.org/tls_init.3

   Servers must prove who they are, and there is no way to turn that off. Trusted are the
   certificates in /usr/share/certificates/mozilla.pem and in the files in
   /etc/certificates, as far as the program can read them. */
#pragma once

#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>

struct tls;
struct tls_config;

#define TLS_PROTOCOL_TLSv1_2 (1 << 3)
#define TLS_PROTOCOL_TLSv1_3 (1 << 4)

struct tls_config *tls_config_new(void);
void tls_config_free(struct tls_config *config);
const char *tls_config_error(struct tls_config *config);
/* Knows "tlsv1.2", "tlsv1.3", "secure" and "default". Unlike in LibreSSL, "tlsv1.2" is
   the oldest that is fine, and doesn't rule out 1.3. */
int tls_config_parse_protocols(uint32_t *protocols, const char *text);
int tls_config_set_protocols(struct tls_config *config, uint32_t protocols);

struct tls *tls_client(void);
int tls_configure(struct tls *tls, struct tls_config *config);
int tls_connect(struct tls *tls, const char *host, const char *port);
/* Takes a socket that is connected. It stays open after `tls_close`. */
int tls_connect_socket(struct tls *tls, int socket, const char *name);
/* `tls_read` returns 0 at the end, also if the server closed the connection without saying
   that this is all. Then `tls_close` returns -1, because someone could have cut it off. A
   program that needs to know must look at that, or at how long the answer should be. */
ssize_t tls_read(struct tls *tls, void *to, size_t size);
ssize_t tls_write(struct tls *tls, const void *from, size_t size);
int tls_close(struct tls *tls);

/* For a program that moves the encrypted bytes itself and can't wait for them, such as Qt. The
   two functions return how many bytes they moved, 0 at the end, -1 if the connection broke, or
   one of these if it has to try again later. After this, `tls_handshake`, `tls_read` and
   `tls_write` return them too, instead of waiting. Then call them again with the same
   arguments. */
#define TLS_WANT_POLLIN -2
#define TLS_WANT_POLLOUT -3
typedef ssize_t (*tls_read_cb)(struct tls *tls, void *to, size_t size, void *argument);
typedef ssize_t (*tls_write_cb)(struct tls *tls, const void *from, size_t size, void *argument);
int tls_connect_cbs(struct tls *tls, tls_read_cb read, tls_write_cb write, void *argument,
                    const char *name);
/* Has to return 0 before anything else is sent or read. */
int tls_handshake(struct tls *tls);
void tls_free(struct tls *tls);
const char *tls_error(struct tls *tls);
