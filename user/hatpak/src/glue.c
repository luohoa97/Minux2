/* What is easier to say in C: getting a file from the web, and looking at directories. */

#include <curl/curl.h>
#include <dirent.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

struct target {
    int file;
    curl_off_t left;
    int is_full;
};

static size_t save(char *data, size_t one, size_t count, void *argument)
{
    struct target *target = argument;
    size_t done = 0;
    (void)one;
    if ((curl_off_t)count > target->left) {
        target->is_full = 1;
        return 0;
    }
    while (done < count) {
        ssize_t written = write(target->file, data + done, count - done);
        if (written <= 0)
            return 0;
        done += written;
    }
    target->left -= count;
    return count;
}

/* Writes what is at this address to a file, if that's at most so many bytes and takes at most so
 * many seconds, or any time with 0. Otherwise, or if
 * anything on the way isn't encrypted, it returns -1 and says why. */
int hatpak_get(const char *url, int file, long long most, long seconds,
               const char *certificates, char *why, size_t size)
{
    static char error[CURL_ERROR_SIZE];
    struct target target = {.file = file, .left = most};
    CURL *curl = curl_easy_init();
    CURLcode result;

    if (!curl) {
        snprintf(why, size, "out of memory");
        return -1;
    }
    error[0] = 0;
    curl_easy_setopt(curl, CURLOPT_URL, url);
    curl_easy_setopt(curl, CURLOPT_PROTOCOLS_STR, "https");
    /* Some web hosts keep large files on another server. */
    curl_easy_setopt(curl, CURLOPT_REDIR_PROTOCOLS_STR, "https");
    curl_easy_setopt(curl, CURLOPT_FOLLOWLOCATION, 1L);
    curl_easy_setopt(curl, CURLOPT_MAXREDIRS, 5L);
    curl_easy_setopt(curl, CURLOPT_FAILONERROR, 1L);
    curl_easy_setopt(curl, CURLOPT_NOSIGNAL, 1L);
    curl_easy_setopt(curl, CURLOPT_CONNECTTIMEOUT, 30L);
    curl_easy_setopt(curl, CURLOPT_TIMEOUT, seconds);
    /* Large files can take long, but not without any progress. */
    curl_easy_setopt(curl, CURLOPT_LOW_SPEED_LIMIT, 1L);
    curl_easy_setopt(curl, CURLOPT_LOW_SPEED_TIME, 60L);
    curl_easy_setopt(curl, CURLOPT_WRITEFUNCTION, save);
    curl_easy_setopt(curl, CURLOPT_WRITEDATA, &target);
    curl_easy_setopt(curl, CURLOPT_ERRORBUFFER, error);
    if (certificates)
        curl_easy_setopt(curl, CURLOPT_CAPATH, certificates);
    result = curl_easy_perform(curl);
    if (result == CURLE_WRITE_ERROR && target.is_full)
        snprintf(why, size, "it's larger than it should be");
    else if (result != CURLE_OK)
        snprintf(why, size, "%s", error[0] ? error : curl_easy_strerror(result));
    curl_easy_cleanup(curl);
    return result == CURLE_OK ? 0 : -1;
}

/* The next name in a directory, without `.` and `..`. Says whether it's a directory too. */
const char *hatpak_next(DIR *directory, int *is_directory)
{
    struct dirent *entry;
    while ((entry = readdir(directory))) {
        if (strcmp(entry->d_name, ".") && strcmp(entry->d_name, "..")) {
            *is_directory = entry->d_type == DT_DIR;
            return entry->d_name;
        }
    }
    return NULL;
}

/* Whether someone could still be working on this, because it changed in the last hour. */
int hatpak_is_recent(const char *path)
{
    struct stat about;
    time_t now = time(NULL);
    /* A time in the future is from a clock that was wrong. */
    return stat(path, &about) == 0 && about.st_mtime <= now && now - about.st_mtime < 3600;
}
