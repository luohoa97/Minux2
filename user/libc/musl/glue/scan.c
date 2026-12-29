/* `scanf` for real files, on top of musl's for text. See `stdio_impl.h`. */

#include "stdio_impl.h"
#include <string.h>

int minux_real_fgetc(FILE *file) __asm__("fgetc");
int minux_real_ungetc(int c, FILE *file) __asm__("ungetc");

enum { ROOM = 64 };

struct reader {
    FILE file;
    size_t end;
    /* musl may write in front of the buffer. */
    unsigned char before[UNGET], buffer[ROOM];
};

/* Always gets a single byte. Those before it stay, for functions that go back. */
static size_t read_one(FILE *file, unsigned char *to, size_t size) {
    struct reader *reader = (struct reader *)file;
    int c = minux_real_fgetc(file->cookie);

    if (c >= 0) {
        if (reader->end == ROOM) {
            memcpy(reader->buffer, reader->buffer + ROOM - UNGET, UNGET);
            reader->end = UNGET;
        }
        reader->buffer[reader->end++] = *to = c;
    }
    file->rpos = file->rend = reader->buffer + reader->end;
    return c >= 0;
}

static void start(struct reader *reader, FILE *real) {
    memset(reader, 0, sizeof *reader);
    reader->file.buf = reader->file.rpos = reader->file.rend = reader->buffer;
    reader->file.buf_size = ROOM;
    reader->file.read = read_one;
    reader->file.cookie = real;
}

/* Gives back what was read too much. */
static void finish(struct reader *reader) {
    while (reader->buffer + reader->end > reader->file.rpos)
        minux_real_ungetc(reader->buffer[--reader->end], reader->file.cookie);
}

int minux_vfscanf(FILE *__restrict file, const char *__restrict format, va_list arguments)
    __asm__("vfscanf");
int minux_vfscanf(FILE *__restrict file, const char *__restrict format, va_list arguments) {
    struct reader reader;

    flockfile(file);
    start(&reader, file);
    int count = vfscanf(&reader.file, format, arguments);
    finish(&reader);
    funlockfile(file);
    return count;
}

int minux_vfwscanf(FILE *__restrict file, const wchar_t *__restrict format, va_list arguments)
    __asm__("vfwscanf");
int minux_vfwscanf(FILE *__restrict file, const wchar_t *__restrict format, va_list arguments) {
    struct reader reader;

    flockfile(file);
    start(&reader, file);
    int count = vfwscanf(&reader.file, format, arguments);
    finish(&reader);
    funlockfile(file);
    return count;
}

/* Between the two of them. */
int fscanf(FILE *__restrict file, const char *__restrict format, ...) {
    va_list arguments;

    va_start(arguments, format);
    int count = vfscanf(file, format, arguments);
    va_end(arguments);
    return count;
}

int ungetc(int c, FILE *file) {
    *--file->rpos = c;
    return c;
}
