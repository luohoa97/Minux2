/* `printf` for real files, on top of musl's for text. See `stdio_impl.h`. */

#include "stdio_impl.h"
#include <errno.h>
#include <unistd.h>

size_t minux_real_fwrite(const void *from, size_t size, size_t count, FILE *file)
    __asm__("fwrite");

/* Pieces are collected here, because each one can be a call to another program. */
enum { ROOM = 256 };

struct writer {
    FILE file;
    unsigned char buffer[ROOM];
    int number;
};

static int write_out(struct writer *writer, const unsigned char *from, size_t size) {
    if (writer->file.cookie)
        return minux_real_fwrite(from, 1, size, writer->file.cookie) == size;
    while (size) {
        ssize_t done = write(writer->number, from, size);
        if (done < 0 && errno == EINTR)
            continue;
        if (done <= 0)
            return 0;
        from += done;
        size -= done;
    }
    return 1;
}

static size_t write_all(FILE *file, const unsigned char *from, size_t size) {
    size_t waiting = file->wpos - file->wbase;

    file->wpos = file->wbase = file->buf;
    if (!write_out((struct writer *)file, file->buf, waiting) ||
        !write_out((struct writer *)file, from, size)) {
        file->flags |= F_ERR;
        return 0;
    }
    return size;
}

static void start(struct writer *writer, FILE *real, int number) {
    writer->file = (FILE){
        .buf = writer->buffer,
        .buf_size = ROOM,
        .write = write_all,
        .cookie = real,
        .lbf = EOF,
    };
    writer->number = number;
}

static int finish(struct writer *writer, int count) {
    write_all(&writer->file, 0, 0);
    return ferror(&writer->file) ? -1 : count;
}

int minux_vfprintf(FILE *__restrict file, const char *__restrict format, va_list arguments)
    __asm__("vfprintf");
int minux_vfprintf(FILE *__restrict file, const char *__restrict format, va_list arguments) {
    struct writer writer;

    flockfile(file);
    start(&writer, file, -1);
    int count = finish(&writer, vfprintf(&writer.file, format, arguments));
    funlockfile(file);
    return count;
}

int vdprintf(int number, const char *__restrict format, va_list arguments) {
    struct writer writer;

    start(&writer, 0, number);
    return finish(&writer, vfprintf(&writer.file, format, arguments));
}

int minux_vfwprintf(FILE *__restrict file, const wchar_t *__restrict format, va_list arguments)
    __asm__("vfwprintf");
int minux_vfwprintf(FILE *__restrict file, const wchar_t *__restrict format, va_list arguments) {
    struct writer writer;

    flockfile(file);
    start(&writer, file, -1);
    int count = finish(&writer, vfwprintf(&writer.file, format, arguments));
    funlockfile(file);
    return count;
}

/* Between the two of them. */
int fprintf(FILE *__restrict file, const char *__restrict format, ...) {
    va_list arguments;

    va_start(arguments, format);
    int count = vfprintf(file, format, arguments);
    va_end(arguments);
    return count;
}
