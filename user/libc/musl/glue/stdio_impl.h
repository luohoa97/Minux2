#pragma once

#include <stdio.h>
#include <stdlib.h>
#include <wchar.h>

/* Those that need a lock take the one in Rust, which everything shares. */
#define FLOCK(file) ((void)0)
#define FUNLOCK(file) ((void)0)

hidden void __getopt_msg(const char *program, const char *message, const char *option,
                         size_t length);

#ifdef MINUX_INNER_FILE
/* musl's `scanf` and `printf` look into a file's buffer. The files here are in Rust and have
   another one. So these parts get a `FILE` of their own, for text or in front of a real file.
   `scan.c` and `print.c` have the functions for that. */
#define UNGET 8
#define F_NOWR 8
#define F_NORD 4
#define F_EOF 16
#define F_ERR 32

struct FILE {
    unsigned flags;
    unsigned char *rpos, *rend, *wend, *wpos, *wbase;
    size_t (*read)(FILE *file, unsigned char *to, size_t size);
    size_t (*write)(FILE *file, const unsigned char *from, size_t size);
    unsigned char *buf;
    size_t buf_size;
    int mode, lock, lbf;
    void *cookie;
    unsigned char *shend;
    off_t shlim, shcnt;
    locale_t locale;
};

hidden int __uflow(FILE *file);
hidden int __toread(FILE *file);
#define __stdio_exit_needed() ((void)0)
#define getc_unlocked(file) ((file)->rpos != (file)->rend ? *(file)->rpos++ : __uflow(file))

hidden int __towrite(FILE *file);
hidden int __overflow(FILE *file, int c);
hidden size_t __fwritex(const unsigned char *from, size_t size, FILE *file);
#define putc_unlocked(c, file)                                                                 \
    ((unsigned char)(c) != (file)->lbf && (file)->wpos != (file)->wend                         \
         ? *(file)->wpos++ = (unsigned char)(c)                                                \
         : __overflow(file, (unsigned char)(c)))
#define ferror(file) (!!((file)->flags & F_ERR))

/* The same functions for real files have the usual names. */
int vfscanf(FILE *__restrict file, const char *__restrict format, va_list arguments)
    __asm__("minux_read_format");
int vfwscanf(FILE *__restrict file, const wchar_t *__restrict format, va_list arguments)
    __asm__("minux_read_wide_format");
int fscanf(FILE *__restrict file, const char *__restrict format, ...)
    __asm__("minux_read_formats");
wint_t fgetwc(FILE *file) __asm__("minux_read_wide");
wint_t getwc(FILE *file) __asm__("minux_read_wide");
wint_t ungetwc(wint_t c, FILE *file) __asm__("minux_unread_wide");
int fwide(FILE *file, int mode) __asm__("minux_be_wide");
int ungetc(int c, FILE *file) __asm__("minux_unread");
int vfprintf(FILE *__restrict file, const char *__restrict format, va_list arguments)
    __asm__("minux_print_format");
int fprintf(FILE *__restrict file, const char *__restrict format, ...)
    __asm__("minux_print_formats");
int vfwprintf(FILE *__restrict file, const wchar_t *__restrict format, va_list arguments)
    __asm__("minux_print_wide_format");
size_t fwrite(const void *__restrict from, size_t size, size_t count, FILE *__restrict file)
    __asm__("minux_print_bytes");
size_t fwrite_unlocked(const void *__restrict from, size_t size, size_t count,
                       FILE *__restrict file) __asm__("minux_print_bytes_unlocked");
wint_t fputwc(wchar_t c, FILE *file) __asm__("minux_print_wide");
wint_t fputwc_unlocked(wchar_t c, FILE *file) __asm__("minux_print_wide_unlocked");
wint_t putwc_unlocked(wchar_t c, FILE *file) __asm__("minux_print_wide_too");
#endif
