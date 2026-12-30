/* Files, and the text and sorting functions that came with them. */

#ifdef __linux__
#define _GNU_SOURCE
#endif
#include "tests.h"

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <getopt.h>
#include <iconv.h>
#include <libgen.h>
#include <locale.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/uio.h>
#include <sys/utsname.h>
#include <unistd.h>
#include <zlib.h>

#define PLACE "/var/tmp/minux-ctests"

static void test_descriptors(void) {
    CHECK(open(PLACE "/none", O_RDONLY) == -1 && errno == ENOENT);
    int file = open(PLACE "/a", O_RDWR | O_CREAT | O_TRUNC, 0644);
    CHECK(file > 2);
    CHECK(open(PLACE "/a", O_RDWR | O_CREAT | O_EXCL, 0644) == -1 && errno == EEXIST);
    CHECK(write(file, "hello world", 11) == 11);
    CHECK(lseek(file, 6, SEEK_SET) == 6);
    char text[20] = "";
    CHECK(read(file, text, sizeof text) == 5 && strcmp(text, "world") == 0);
    CHECK(read(file, text, sizeof text) == 0);
    CHECK(pread(file, text, 5, 0) == 5 && memcmp(text, "hello", 5) == 0);

    /* Copies share the position. */
    int copy = dup(file);
    CHECK(copy > file && lseek(copy, 2, SEEK_SET) == 2 && lseek(file, 0, SEEK_CUR) == 2);
    CHECK(close(copy) == 0 && close(copy) == -1 && errno == EBADF);

    struct stat about;
    CHECK(fstat(file, &about) == 0 && S_ISREG(about.st_mode) && about.st_size == 11);
    CHECK(stat(PLACE, &about) == 0 && S_ISDIR(about.st_mode));
    CHECK(stat(PLACE "/./x/../a", &about) == -1 || about.st_size == 11);
    /* Whether it could be started isn't the same everywhere: Minux doesn't ask the mode. */
    CHECK(access(PLACE "/a", R_OK | W_OK) == 0);
    CHECK(access(PLACE, R_OK | W_OK | X_OK) == 0);
    CHECK(utimes(PLACE "/a", NULL) == 0);
    CHECK(utimes(PLACE "/none", NULL) == -1 && errno == ENOENT);

#ifndef __linux__
    /* A copy would never see what this writes later. */
    CHECK(mmap(NULL, 11, PROT_READ, MAP_SHARED, file, 0) == MAP_FAILED && errno == ENODEV);
#endif
    char *pages = mmap(NULL, 11, PROT_READ, MAP_PRIVATE, file, 0);
    CHECK(pages != MAP_FAILED && memcmp(pages, "hello world", 11) == 0);
    CHECK(munmap(pages, 11) == 0);
    CHECK((fcntl(file, F_GETFL) & O_ACCMODE) == O_RDWR);
    CHECK(close(file) == 0);

    file = open(PLACE "/a", O_RDONLY);
    CHECK(write(file, "x", 1) == -1 && errno == EBADF);
    CHECK(close(file) == 0);
    CHECK(open(PLACE, O_WRONLY) == -1 && errno == EISDIR);
}

static void test_streams(void) {
    FILE *file = fopen(PLACE "/b", "w");
    CHECK(file != NULL);
    /* More than fits in a buffer. */
    for (int i = 0; i < 1000; i++)
        fprintf(file, "line %d\n", i);
    CHECK(ftell(file) == 8890);
    CHECK(fclose(file) == 0);

    file = fopen(PLACE "/b", "r+");
    char line[32];
    for (int i = 0; i < 300; i++)
        CHECK(fgets(line, sizeof line, file) == line);
    CHECK(strcmp(line, "line 299\n") == 0);
    CHECK(ftell(file) == 2590);
    int c = getc(file);
    CHECK(c == 'l' && ungetc(c, file) == 'l' && getc(file) == 'l');
    /* Changes from reading to writing, and back. */
    CHECK(fseek(file, 5, SEEK_SET) == 0 && fputs("X", file) >= 0);
    rewind(file);
    CHECK(fgets(line, sizeof line, file) && strcmp(line, "line X\n") == 0);
    static char all[10000];
    CHECK(fseek(file, 0, SEEK_SET) == 0);
    CHECK(fread(all, 1, sizeof all, file) == 8890 && feof(file) && !ferror(file));
    CHECK(strcmp(all + 8881, "line 999\n") == 0);
    CHECK(fclose(file) == 0);

    file = fopen(PLACE "/b", "a");
    CHECK(fputs("no end", file) >= 0 && fclose(file) == 0);
    file = fdopen(open(PLACE "/b", O_RDONLY), "r");
    CHECK(file && fseek(file, -10, SEEK_END) == 0);
    char *made = NULL;
    size_t size = 0;
    CHECK(getline(&made, &size, file) == 4 && strcmp(made, "999\n") == 0);
    CHECK(getline(&made, &size, file) == 6 && strcmp(made, "no end") == 0);
    CHECK(getline(&made, &size, file) == -1);
    free(made);
    CHECK(fclose(file) == 0);
    CHECK(fopen(PLACE "/none", "r") == NULL && errno == ENOENT);

    file = fopen(PLACE "/b", "r");
    CHECK(getc(file) == 'l' && freopen(PLACE "/c", "w", file) == file);
    CHECK(fputs("another", file) >= 0 && freopen(PLACE "/c", "r", file) == file);
    CHECK(fgets(line, sizeof line, file) && strcmp(line, "another") == 0);
    CHECK(freopen(PLACE "/none", "r", file) == NULL && errno == ENOENT);
    CHECK(remove(PLACE "/c") == 0);
}

static int by_name(const void *a, const void *b) {
    return strcmp(*(char *const *)a, *(char *const *)b);
}

static void test_nameless_file(void) {
    FILE *file = tmpfile();
    CHECK(file != NULL && fputs("nobody sees this", file) >= 0);
    rewind(file);
    char text[20] = "";
    CHECK(fgets(text, sizeof text, file) != NULL && strcmp(text, "nobody sees this") == 0);
    CHECK(fclose(file) == 0);
    CHECK(strcmp(localeconv()->decimal_point, ".") == 0);
}

static void test_directories(void) {
    CHECK(rename(PLACE "/b", PLACE "/c") == 0 && access(PLACE "/b", F_OK) == -1);
    mkdir(PLACE "/d", 0755);
    CHECK(fclose(fopen(PLACE "/d/one", "w")) == 0 && fclose(fopen(PLACE "/d/two", "w")) == 0);
    DIR *directory = opendir(PLACE);
    CHECK(directory != NULL);
    char *names[8];
    int count = 0;
    struct dirent *entry;
    while ((entry = readdir(directory)) && count < 8) {
        if (entry->d_name[0] == '.')
            continue;
        CHECK(entry->d_type == (strcmp(entry->d_name, "d") ? DT_REG : DT_DIR));
        names[count++] = strdup(entry->d_name);
    }
    CHECK(closedir(directory) == 0);
    qsort(names, count, sizeof *names, by_name);
    CHECK(count == 3 && !strcmp(names[0], "a") && !strcmp(names[1], "c") && !strcmp(names[2], "d"));
    while (count > 0)
        free(names[--count]);
    CHECK(opendir(PLACE "/a") == NULL && errno == ENOTDIR);
    CHECK(unlink(PLACE "/a") == 0 && remove(PLACE "/c") == 0);
    CHECK(unlink(PLACE "/d/one") == 0 && unlink(PLACE "/d/two") == 0);
    CHECK(unlink(PLACE "/a") == -1 && errno == ENOENT);

    /* Whoever has a file open keeps it, but its name is free at once. */
    char name[] = "/tmp/minux-XXXXXX";
    int file = mkstemp(name);
    CHECK(file >= 0 && unlink(name) == 0 && access(name, F_OK) == -1 && errno == ENOENT);
    int other = open(name, O_RDWR | O_CREAT | O_EXCL, 0600);
    CHECK(other >= 0 && write(other, "no", 2) == 2);
    char text[10] = "";
    CHECK(write(file, "yes", 3) == 3 && lseek(file, 0, SEEK_SET) == 0);
    CHECK(read(file, text, sizeof text) == 3 && !strcmp(text, "yes") && close(file) == 0);
    CHECK(access(name, F_OK) == 0 && close(other) == 0 && unlink(name) == 0);
}

static int by_first(const void *a, const void *b) { return *(const char *)a - *(const char *)b; }

static void test_text(void) {
    char items[] = "c1b1a1c2b2a2b3";
    qsort(items, 7, 2, by_first);
    CHECK(strcmp(items, "a1a2b1b2b3c1c2") == 0);
    CHECK(bsearch("c", items, 7, 2, by_first) >= (void *)(items + 10));
    CHECK(bsearch("d", items, 7, 2, by_first) == NULL);

    char text[32];
    CHECK(stpcpy(text, "ab") == text + 2 && !strcmp(strcat(text, "cd"), "abcd"));
    CHECK(strspn("aabbc", "ab") == 4 && strcspn("aabbc", "cb") == 2);
    CHECK(!strcmp(strpbrk("key=value", ":="), "=value") && strpbrk("key", "=") == NULL);
    CHECK(*strchrnul("abc", 'x') == 0 && strnlen("abc", 2) == 2);
    char *copy = strndup("abcdef", 3);
    CHECK(!strcmp(copy, "abc"));
    free(copy);
    strcpy(text, "::one:two::");
    char *rest;
    CHECK(!strcmp(strtok_r(text, ":", &rest), "one"));
    CHECK(!strcmp(strtok_r(NULL, ":", &rest), "two") && strtok_r(NULL, ":", &rest) == NULL);
    CHECK(!strcmp(strerror(ENOENT), "No such file or directory"));

    char *end;
    errno = 0;
    CHECK(strtoul("18446744073709551615z", &end, 10) == -1ul && *end == 'z' && errno == 0);
    CHECK(strtoul("99999999999999999999", NULL, 10) == -1ul && errno == ERANGE);
    CHECK(strtol("-0x10", NULL, 16) == -16);
    CHECK(newlocale(LC_ALL_MASK, "xx_XX", 0) == NULL && newlocale(LC_ALL_MASK, "C", 0) != NULL);
}

static void test_times(void) {
    struct timeval early = {1, 900000}, late = {2, 100000}, later = {2, 100001};
    CHECK(timercmp(&early, &late, <) && !timercmp(&late, &early, <));
    CHECK(timercmp(&later, &late, >) && timercmp(&late, &late, ==));
    CHECK(timercmp(&late, &later, !=));
}

/* What NetSurf and its libraries needed. */
static int constructed;
static __attribute__((constructor)) void construct(void) { constructed++; }

static int starts_with_z(const struct dirent *entry) { return entry->d_name[0] == 'z'; }

static void test_browser_needs(void) {
    CHECK(constructed == 1);

    int file = open(PLACE "/z2", O_RDWR | O_CREAT | O_TRUNC, 0644);
    CHECK(write(file, "hello world", 11) == 11 && lseek(file, 3, SEEK_SET) == 3);
    CHECK(pwrite(file, "W", 1, 6) == 1 && lseek(file, 0, SEEK_CUR) == 3);
    CHECK(pwrite(file, "W", 1, -1) == -1 && errno == EINVAL);
    char text[40] = "";
    CHECK(pread(file, text, sizeof text, 0) == 11 && strcmp(text, "hello World") == 0);
    CHECK(close(file) == 0);
    int ends[2];
    CHECK(pipe(ends) == 0 && pwrite(ends[1], "x", 1, 0) == -1 && errno == ESPIPE);
    CHECK(close(ends[0]) == 0 && close(ends[1]) == 0);

    gzFile packed = gzopen(PLACE "/z1", "wb");
    CHECK(packed != NULL);
    for (int i = 0; i < 1000; i++)
        CHECK(gzputs(packed, "again and ") == 10);
    CHECK(gzclose(packed) == Z_OK);
    struct stat about;
    CHECK(stat(PLACE "/z1", &about) == 0 && about.st_size > 20 && about.st_size < 200);
    packed = gzopen(PLACE "/z1", "rb");
    static char unpacked[10001];
    CHECK(gzread(packed, unpacked, sizeof unpacked) == 10000 && gzeof(packed));
    CHECK(gzclose(packed) == Z_OK && !strncmp(unpacked + 9990, "again and ", 10));

    struct dirent **found;
    CHECK(scandir(PLACE, &found, starts_with_z, alphasort) == 2);
    CHECK(!strcmp(found[0]->d_name, "z1") && !strcmp(found[1]->d_name, "z2"));
    free(found[0]);
    free(found[1]);
    free(found);
    CHECK(unlink(PLACE "/z1") == 0 && unlink(PLACE "/z2") == 0);

    strcpy(text, ",one,,two");
    CHECK(!strcmp(strtok(text, ","), "one") && !strcmp(strtok(NULL, ","), "two"));
    CHECK(strtok(NULL, ",") == NULL);

    iconv_t to = iconv_open("UTF-8", "ISO-8859-1");
    CHECK(to != (iconv_t)-1);
    char from[] = "caf\xe9", *in = from, *out = text;
    size_t left = 4, room = sizeof text;
    CHECK(iconv(to, &in, &left, &out, &room) == 0 && left == 0 && room == sizeof text - 5);
    CHECK(!memcmp(text, "caf\xc3\xa9", 5) && iconv_close(to) == 0);
    CHECK(iconv_open("UTF-8", "no-such-thing") == (iconv_t)-1 && errno == EINVAL);

    char *arguments[] = {"program", "-a", "--size=5", "-bvalue", "rest", NULL};
    struct option options[] = {{"size", required_argument, NULL, 's'}, {0}};
    optind = 1;
    CHECK(getopt_long(5, arguments, "ab:", options, NULL) == 'a');
    CHECK(getopt_long(5, arguments, "ab:", options, NULL) == 's' && !strcmp(optarg, "5"));
    CHECK(getopt_long(5, arguments, "ab:", options, NULL) == 'b' && !strcmp(optarg, "value"));
    CHECK(getopt_long(5, arguments, "ab:", options, NULL) == -1 && optind == 4);
}

int test_files(void) {
    test_times();
    mkdir(PLACE, 0755);
    test_descriptors();
    test_streams();
    test_nameless_file();
    test_directories();
    test_browser_needs();
    test_text();
    struct utsname system;
    CHECK(uname(&system) == 0);
    printf("%s on %s\n", system.sysname, system.machine);
    return failures;
}

/* Runs after the test above, and needs /usr to read and /var/tmp to write. */
int test_file_service(void) {
    char text[64] = "";
    int file = open("/usr/lib/os-release", O_RDONLY);
    CHECK(file >= 0 && read(file, text, 10) == 10 && close(file) == 0);
    CHECK(memchr(text, '=', 10) != NULL);
    file = open("/var/tmp/../../usr/lib/os-release", O_RDONLY);
    CHECK(file >= 0 && close(file) == 0);
    CHECK(access("/usr/lib/os-release", R_OK) == 0);
    CHECK(access("/usr/lib/os-release", W_OK) == -1 && errno == EACCES);
    CHECK(open("/usr/lib/os-release", O_RDWR) == -1 && errno == EACCES);
    CHECK(open("/usr/new", O_WRONLY | O_CREAT, 0644) == -1 && errno == EACCES);
    /* It exists, but not for this program. */
    CHECK(open("/etc/hostname", O_RDONLY) == -1 && errno == ENOENT);

    int usr = 0, var = 0;
    DIR *directory = opendir("/");
    struct dirent *entry;
    while ((entry = readdir(directory))) {
        usr += strcmp(entry->d_name, "usr") == 0;
        var += strcmp(entry->d_name, "var") == 0;
        CHECK(entry->d_type == DT_DIR);
    }
    CHECK(closedir(directory) == 0 && usr == 1 && var == 1);

    CHECK(mkdir(PLACE, 0755) == -1 && errno == EEXIST);
    CHECK(rmdir(PLACE) == -1 && errno == ENOTEMPTY);
    CHECK(rmdir(PLACE "/d") == 0 && rmdir(PLACE "/d") == -1 && errno == ENOENT);
    CHECK(mkdir(PLACE "/no/where", 0755) == -1 && errno == ENOENT);

    /* More than fits in the shared buffer. */
    enum { SIZE = 200000 };
    unsigned char *large = malloc(SIZE);
    for (int i = 0; i < SIZE; i++)
        large[i] = i * 31 >> 3;
    file = open(PLACE "/large", O_RDWR | O_CREAT | O_EXCL, 0644);
    CHECK(write(file, large, SIZE) == SIZE && lseek(file, 0, SEEK_END) == SIZE);
    unsigned char *pages = mmap(NULL, SIZE, PROT_READ, MAP_PRIVATE, file, 0);
    CHECK(pages != MAP_FAILED && memcmp(pages, large, SIZE) == 0 && munmap(pages, SIZE) == 0);
    free(large);
    CHECK(ftruncate(file, 3) == 0 && ftruncate(file, 5) == 0);
    int other = open(PLACE "/large", O_WRONLY | O_APPEND);
    CHECK(write(other, "end", 3) == 3 && lseek(other, 0, SEEK_CUR) == 8 && close(other) == 0);
    CHECK(pread(file, text, sizeof text, 3) == 5 && memcmp(text, "\0\0end", 5) == 0);

    struct stat about, same;
    CHECK(fstat(file, &about) == 0 && stat(PLACE "/large", &same) == 0);
    CHECK(about.st_ino == same.st_ino && about.st_size == 8);
    CHECK(about.st_mtim.tv_sec > 0 || about.st_mtim.tv_nsec > 0);
    CHECK((about.st_mode & 0777) == 0644);

    /* The mode is only a number that stays. */
    CHECK(fchmod(file, 0) == 0 && stat(PLACE "/large", &same) == 0);
    CHECK(S_ISREG(same.st_mode) && (same.st_mode & 07777) == 0);
    CHECK(access(PLACE "/large", R_OK | W_OK | X_OK) == 0);
    CHECK(chmod(PLACE "/large", 0751) == 0 && stat(PLACE "/large", &same) == 0);
    CHECK((same.st_mode & 07777) == 0751 && same.st_mtim.tv_sec == about.st_mtim.tv_sec);
    CHECK(chmod(PLACE "/none", 0755) == -1 && errno == ENOENT);
    CHECK(chmod("/usr/lib/os-release", 0777) == -1 && errno == EACCES);

    /* Locks. Only other processes can be in the way so the unit tests of `files-core` have the rest. */
    struct flock lock = {.l_type = F_WRLCK, .l_whence = SEEK_SET, .l_start = 2, .l_len = 3};
    CHECK(fcntl(file, F_SETLK, &lock) == 0 && fcntl(file, F_SETLKW, &lock) == 0);
    CHECK(fcntl(file, F_GETLK, &lock) == 0 && lock.l_type == F_UNLCK);
    lock.l_whence = SEEK_END, lock.l_start = 0, lock.l_len = -8;
    CHECK(fcntl(file, F_SETLK, &lock) == 0);
    lock.l_len = -9;
    CHECK(fcntl(file, F_SETLK, &lock) == -1 && errno == EINVAL);
    int no_file[2];
    CHECK(pipe(no_file) == 0);
    lock.l_whence = SEEK_SET, lock.l_len = 0;
    CHECK(fcntl(no_file[0], F_SETLK, &lock) == -1 && errno == EINVAL);
    CHECK(close(no_file[0]) == 0 && close(no_file[1]) == 0);

    /* Files can't leave the service by getting another name. */
    CHECK(rename(PLACE "/large", "/elsewhere") == -1 && errno == EXDEV);
    /* It stays for those who have it open. */
    CHECK(unlink(PLACE "/large") == 0 && access(PLACE "/large", F_OK) == -1);
    CHECK(pread(file, text, 3, 5) == 3 && memcmp(text, "end", 3) == 0 && close(file) == 0);

    /* Closing gives the numbers back, here and in the service. */
    for (int i = 0; i < 300; i++) {
        file = open(PLACE, O_RDONLY | O_DIRECTORY);
        CHECK(file == 3 && close(file) == 0);
        directory = opendir(PLACE);
        CHECK(directory && !strcmp(readdir(directory)->d_name, "."));
        CHECK(!strcmp(readdir(directory)->d_name, "..") && readdir(directory) == NULL);
        CHECK(closedir(directory) == 0);
    }

    /* The current directory, and paths from an open one. */
    char *where = getcwd(NULL, 0);
    CHECK(strcmp(where, "/") == 0 && getcwd(text, 1) == NULL && errno == ERANGE);
    free(where);
    CHECK(chdir(PLACE "/none") == -1 && errno == ENOENT);
    CHECK(chdir("usr/lib/os-release") == -1 && errno == ENOTDIR);
    CHECK(chdir(PLACE) == 0 && strcmp(getcwd(text, sizeof text), PLACE) == 0);
    CHECK(mkdir("sub", 0755) == 0);
    int sub = open("sub", O_RDONLY | O_DIRECTORY);
    CHECK((file = openat(sub, "file", O_WRONLY | O_CREAT, 0644)) >= 0 && close(file) == 0);
    CHECK(access("sub/file", F_OK) == 0 && access(PLACE "/sub/../sub/file", F_OK) == 0);
    CHECK(mkdirat(sub, "deep", 0755) == 0 && fstatat(sub, "deep", &about, 0) == 0);
    CHECK(S_ISDIR(about.st_mode) && fstatat(sub, "/usr", &about, 0) == 0);
    int numbers = 0;
    directory = fdopendir(dup(sub));
    while ((entry = readdir(directory)))
        numbers++;
    rewinddir(directory);
    CHECK(numbers == 4 && readdir(directory) != NULL && closedir(directory) == 0);
    CHECK(renameat(sub, "file", AT_FDCWD, "moved") == 0 && unlink("moved") == 0);
    CHECK(unlinkat(sub, "deep", 0) == -1 && errno == EISDIR);
    CHECK(unlinkat(sub, "deep", AT_REMOVEDIR) == 0);
    CHECK(openat(1, "file", O_RDONLY) == -1 && errno == ENOTDIR);
    CHECK(fchdir(sub) == 0 && chdir("../..") == 0 && close(sub) == 0);
    CHECK(strcmp(getcwd(text, sizeof text), dirname(strdup(PLACE))) == 0);
    CHECK(chdir("/") == 0 && rmdir(PLACE "/sub") == 0);
    CHECK(readlink("/usr", text, sizeof text) == -1 && errno == EINVAL);
    CHECK(utimensat(AT_FDCWD, "/usr/lib/os-release", NULL, 0) == -1 && errno == EACCES);
    CHECK(rmdir(PLACE) == 0);

    /* Directories that are only on the way to others are different ones, too. */
    CHECK(stat("/", &about) == 0 && stat("/var", &same) == 0 && about.st_ino != same.st_ino);

    struct iovec pieces[] = {{"one ", 4}, {"", 0}, {"two", 3}};
    file = open("pieces", O_RDWR | O_CREAT, 0644);
    CHECK(writev(file, pieces, 3) == 7 && dup2(file, 40) == 40 && close(file) == 0);
    CHECK(pread(40, text, 7, 0) == 7 && memcmp(text, "one two", 7) == 0 && close(40) == 0);
    return failures;
}
