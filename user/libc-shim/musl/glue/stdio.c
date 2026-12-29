/* The parts of `stdio.h` that only use other parts of it. */

#include "stdio_impl.h"
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define WITH_ARGUMENTS(call) \
    va_list arguments; \
    va_start(arguments, format); \
    int result = call; \
    va_end(arguments); \
    return result

int scanf(const char *format, ...) { WITH_ARGUMENTS(vfscanf(stdin, format, arguments)); }
int fscanf(FILE *file, const char *format, ...) {
    WITH_ARGUMENTS(vfscanf(file, format, arguments));
}
int vscanf(const char *format, va_list arguments) { return vfscanf(stdin, format, arguments); }

/* The names that glibc's headers use. */
weak_alias(scanf, __isoc99_scanf);
weak_alias(fscanf, __isoc99_fscanf);

int getchar(void) { return fgetc(stdin); }

int getw(FILE *file) {
    int number;
    return fread(&number, sizeof number, 1, file) ? number : EOF;
}

int putw(int number, FILE *file) { return fwrite(&number, sizeof number, 1, file) ? 0 : EOF; }

void setbuffer(FILE *file, char *buffer, size_t size) {
    setvbuf(file, buffer, buffer ? _IOFBF : _IONBF, size);
}
void setlinebuf(FILE *file) { setvbuf(file, 0, _IOLBF, 0); }

int fgetpos(FILE *file, fpos_t *position) {
    off_t now = ftello(file);
    if (now < 0)
        return -1;
    *position = now;
    return 0;
}
int fsetpos(FILE *file, const fpos_t *position) { return fseeko(file, *position, SEEK_SET); }

/* Random, and usable in a file's name. Always six characters. */
char *__randname(char *text) {
    unsigned char bytes[6];

    getentropy(bytes, sizeof bytes);
    for (int i = 0; i < 6; i++)
        text[i] = 'A' + (bytes[i] & 15) + (bytes[i] & 16) * 2;
    return text;
}

char *tempnam(const char *directory, const char *start) {
    char *path = 0;

    if (!directory)
        directory = P_tmpdir;
    if (!start)
        start = "temp";
    if (asprintf(&path, "%s/%s_XXXXXX", directory, start) < 0)
        return 0;
    if (!*mktemp(path)) {
        free(path);
        return 0;
    }
    return path;
}

char *tmpnam(char *to) {
    static char own[L_tmpnam];

    strcpy(own, "/tmp/tmpnam_XXXXXX");
    if (!*mktemp(own))
        return 0;
    return to ? strcpy(to, own) : own;
}

FILE *popen(const char *command, const char *mode) {
    errno = ENOSYS;
    return 0;
}
int pclose(FILE *file) {
    errno = ECHILD;
    return -1;
}

int ftrylockfile(FILE *file) {
    flockfile(file);
    return 0;
}

int getc_unlocked(FILE *file) { return fgetc(file); }
int fgetc_unlocked(FILE *file) { return fgetc(file); }
int getchar_unlocked(void) { return fgetc(stdin); }
int putc_unlocked(int c, FILE *file) { return fputc(c, file); }
int fputc_unlocked(int c, FILE *file) { return fputc(c, file); }
int putchar_unlocked(int c) { return fputc(c, stdout); }
char *fgets_unlocked(char *to, int size, FILE *file) { return fgets(to, size, file); }
int fputs_unlocked(const char *text, FILE *file) { return fputs(text, file); }
size_t fread_unlocked(void *to, size_t size, size_t count, FILE *file) {
    return fread(to, size, count, file);
}
size_t fwrite_unlocked(const void *from, size_t size, size_t count, FILE *file) {
    return fwrite(from, size, count, file);
}
int fflush_unlocked(FILE *file) { return fflush(file); }
int feof_unlocked(FILE *file) { return feof(file); }
int ferror_unlocked(FILE *file) { return ferror(file); }
void clearerr_unlocked(FILE *file) { clearerr(file); }
int fileno_unlocked(FILE *file) { return fileno(file); }

/* Wide characters. They are UTF-8 in files, so all of this goes through the functions for
   bytes. */

wint_t fgetwc(FILE *file) {
    mbstate_t state = {0};
    wchar_t result;
    int c;

    flockfile(file);
    for (int count = 0; (c = fgetc(file)) != EOF; count++) {
        char byte = c;
        size_t used = mbrtowc(&result, &byte, 1, &state);
        if (used == (size_t)-1) {
            /* It may start a character of its own. */
            if (count)
                ungetc(c, file);
            break;
        }
        if (used != (size_t)-2) {
            funlockfile(file);
            return result;
        }
    }
    if (c == EOF && !mbsinit(&state))
        errno = EILSEQ;
    funlockfile(file);
    return WEOF;
}
wint_t getwc(FILE *file) { return fgetwc(file); }
wint_t getwchar(void) { return fgetwc(stdin); }

wint_t ungetwc(wint_t c, FILE *file) {
    char bytes[MB_LEN_MAX];
    size_t count = c == WEOF ? (size_t)-1 : wcrtomb(bytes, c, 0);

    if (count == (size_t)-1)
        return WEOF;
    while (count--)
        if (ungetc((unsigned char)bytes[count], file) == EOF)
            return WEOF;
    return c;
}

wchar_t *fgetws(wchar_t *__restrict to, int size, FILE *__restrict file) {
    wchar_t *next = to;

    if (size < 1)
        return 0;
    while (--size) {
        wint_t c = fgetwc(file);
        if (c == WEOF)
            break;
        *next++ = c;
        if (c == '\n')
            break;
    }
    *next = 0;
    return ferror(file) || (next == to && size) ? 0 : to;
}

wint_t fputwc(wchar_t c, FILE *file) {
    char bytes[MB_LEN_MAX];
    size_t count = wcrtomb(bytes, c, 0);

    return count != (size_t)-1 && fwrite(bytes, 1, count, file) == count ? c : WEOF;
}
wint_t putwc(wchar_t c, FILE *file) { return fputwc(c, file); }
wint_t putwchar(wchar_t c) { return fputwc(c, stdout); }

int fputws(const wchar_t *__restrict text, FILE *__restrict file) {
    for (; *text; text++)
        if (fputwc(*text, file) == WEOF)
            return -1;
    return 0;
}

/* Files don't have to decide. */
int fwide(FILE *file, int mode) { return mode; }

static char *narrow(const wchar_t *text) {
    size_t size = wcstombs(0, text, 0) + 1;
    char *result = size ? malloc(size) : 0;

    if (result)
        wcstombs(result, text, size);
    return result;
}

/* `printf` with the format in UTF-8. A width counts bytes. */
static char *print(const wchar_t *format, va_list arguments) {
    char *bytes = narrow(format), *result = 0;

    if (bytes && vasprintf(&result, bytes, arguments) < 0)
        result = 0;
    free(bytes);
    return result;
}

int vfwprintf(FILE *__restrict file, const wchar_t *__restrict format, va_list arguments) {
    char *text = print(format, arguments);
    int count = text ? (int)mbstowcs(0, text, 0) : -1;

    if (text && fputs(text, file) < 0)
        count = -1;
    free(text);
    return count;
}

int vswprintf(wchar_t *__restrict to, size_t size, const wchar_t *__restrict format,
              va_list arguments) {
    char *text = print(format, arguments);
    size_t count = text && size ? mbstowcs(to, text, size) : (size_t)-1;

    free(text);
    if (count < size)
        return count;
    if (count == size)
        errno = EOVERFLOW;
    if (size)
        to[count == size ? size - 1 : 0] = 0;
    return -1;
}

int vwprintf(const wchar_t *__restrict format, va_list arguments) {
    return vfwprintf(stdout, format, arguments);
}
int wprintf(const wchar_t *__restrict format, ...) {
    WITH_ARGUMENTS(vfwprintf(stdout, format, arguments));
}
int fwprintf(FILE *__restrict file, const wchar_t *__restrict format, ...) {
    WITH_ARGUMENTS(vfwprintf(file, format, arguments));
}
int swprintf(wchar_t *__restrict to, size_t size, const wchar_t *__restrict format, ...) {
    WITH_ARGUMENTS(vswprintf(to, size, format, arguments));
}
int vwscanf(const wchar_t *__restrict format, va_list arguments) {
    return vfwscanf(stdin, format, arguments);
}
int wscanf(const wchar_t *__restrict format, ...) {
    WITH_ARGUMENTS(vfwscanf(stdin, format, arguments));
}
int fwscanf(FILE *__restrict file, const wchar_t *__restrict format, ...) {
    WITH_ARGUMENTS(vfwscanf(file, format, arguments));
}

char *gets(char *to) {
    size_t length = 0;
    int next;

    while ((next = getchar()) != EOF && next != '\n')
        to[length++] = next;
    to[length] = 0;
    return next == EOF && !length ? 0 : to;
}
