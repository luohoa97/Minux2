/* What is easier to say in C: a download that waits until someone wants the next part. */

#include <curl/curl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

struct download {
    CURL *easy;
    CURLM *multi;
    struct curl_slist *headers;
    size_t count;
    int is_paused;
    int is_done;
    CURLcode result;
    long status;
    char challenge[2048];
    char error[CURL_ERROR_SIZE];
    char data[256 << 10];
};

static size_t save(char *data, size_t one, size_t count, void *argument)
{
    struct download *download = argument;
    long status = 0;
    (void)one;
    curl_easy_getinfo(download->easy, CURLINFO_RESPONSE_CODE, &status);
    /* Whatever a registry says about a problem, it's for other programs. */
    if (status >= 300)
        return count;
    if (count > sizeof(download->data) - download->count) {
        download->is_paused = 1;
        return CURL_WRITEFUNC_PAUSE;
    }
    memcpy(download->data + download->count, data, count);
    download->count += count;
    return count;
}

static size_t read_header(char *line, size_t one, size_t count, void *argument)
{
    static const char name[] = "www-authenticate:";
    struct download *download = argument;
    size_t start = sizeof(name) - 1;
    (void)one;
    if (count > 5 && !strncmp(line, "HTTP/", 5))
        download->challenge[0] = 0;
    if (count > start && !strncasecmp(line, name, start) && !download->challenge[0])
        snprintf(download->challenge, sizeof(download->challenge), "%.*s", (int)(count - start),
                 line + start);
    return count;
}

void system_close(struct download *download)
{
    if (download->multi && download->easy)
        curl_multi_remove_handle(download->multi, download->easy);
    curl_easy_cleanup(download->easy);
    curl_multi_cleanup(download->multi);
    curl_slist_free_all(download->headers);
    free(download);
}

static int add_header(struct download *download, const char *header)
{
    struct curl_slist *all;
    if (!header)
        return 1;
    all = curl_slist_append(download->headers, header);
    if (all)
        download->headers = all;
    return !!all;
}

/* The two headers can be missing. Curl doesn't send them on to another server. Returns null if
 * there is no memory. */
struct download *system_open(const char *url, const char *accept, const char *token,
                             const char *certificates)
{
    struct download *download = calloc(1, sizeof(*download));
    CURL *curl;
    if (!download)
        return NULL;
    download->easy = curl = curl_easy_init();
    download->multi = curl_multi_init();
    if (!curl || !download->multi || !add_header(download, accept) ||
        !add_header(download, token)) {
        system_close(download);
        return NULL;
    }
    curl_easy_setopt(curl, CURLOPT_URL, url);
    curl_easy_setopt(curl, CURLOPT_PROTOCOLS_STR, "https");
    /* Most registries keep the files on another server. */
    curl_easy_setopt(curl, CURLOPT_REDIR_PROTOCOLS_STR, "https");
    curl_easy_setopt(curl, CURLOPT_FOLLOWLOCATION, 1L);
    curl_easy_setopt(curl, CURLOPT_MAXREDIRS, 5L);
    curl_easy_setopt(curl, CURLOPT_NOSIGNAL, 1L);
    curl_easy_setopt(curl, CURLOPT_CONNECTTIMEOUT, 30L);
    /* Large images can take long, but not without any progress. */
    curl_easy_setopt(curl, CURLOPT_LOW_SPEED_LIMIT, 1L);
    curl_easy_setopt(curl, CURLOPT_LOW_SPEED_TIME, 60L);
    curl_easy_setopt(curl, CURLOPT_HTTPHEADER, download->headers);
    curl_easy_setopt(curl, CURLOPT_WRITEFUNCTION, save);
    curl_easy_setopt(curl, CURLOPT_WRITEDATA, download);
    curl_easy_setopt(curl, CURLOPT_HEADERFUNCTION, read_header);
    curl_easy_setopt(curl, CURLOPT_HEADERDATA, download);
    curl_easy_setopt(curl, CURLOPT_ERRORBUFFER, download->error);
    if (certificates)
        curl_easy_setopt(curl, CURLOPT_CAPATH, certificates);
    if (curl_multi_add_handle(download->multi, curl) != CURLM_OK) {
        system_close(download);
        return NULL;
    }
    return download;
}

/* Waits for the next part, which stays until the next call. Returns its size, 0 at the end, or
 * -1 if the server didn't send everything. */
long system_next(struct download *download, const char **data)
{
    download->count = 0;
    if (download->is_paused) {
        download->is_paused = 0;
        /* This can already call `save`. */
        curl_easy_pause(download->easy, CURLPAUSE_CONT);
    }
    while (!download->count && !download->is_done) {
        CURLMsg *message;
        int running, left;
        if (curl_multi_perform(download->multi, &running) != CURLM_OK) {
            download->result = CURLE_OUT_OF_MEMORY;
            download->is_done = 1;
        }
        while ((message = curl_multi_info_read(download->multi, &left))) {
            if (message->msg == CURLMSG_DONE) {
                download->result = message->data.result;
                download->is_done = 1;
            }
        }
        if (!download->count && !download->is_done)
            curl_multi_poll(download->multi, NULL, 0, 1000, NULL);
    }
    curl_easy_getinfo(download->easy, CURLINFO_RESPONSE_CODE, &download->status);
    *data = download->data;
    if (download->count)
        return download->count;
    return download->result == CURLE_OK ? 0 : -1;
}

/* What the server said, such as 200 or 404, or 0 before that. */
long system_status(const struct download *download)
{
    return download->status;
}

/* What the server wants to know, if that's why it refused. */
const char *system_challenge(const struct download *download)
{
    return download->challenge;
}

const char *system_why(const struct download *download)
{
    return download->error[0] ? download->error : curl_easy_strerror(download->result);
}
