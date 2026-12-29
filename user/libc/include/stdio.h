/* Part of Minux's C library. */
#pragma once

#include <stdarg.h>
#include <stddef.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct FILE FILE;

extern FILE *const stdin;
extern FILE *const stdout;
extern FILE *const stderr;

#define EOF (-1)
#define BUFSIZ 1024
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2

/* Files are only in memory. See `files.rs`. */
FILE *tmpfile(void);
FILE *fopen(const char *path, const char *mode);
FILE *freopen(const char *path, const char *mode, FILE *file);
FILE *fdopen(int file, const char *mode);
FILE *open_memstream(char **text, size_t *length);
/* A stream that calls functions. Only writing works. */
typedef struct {
    ssize_t (*read)(void *cookie, char *to, size_t size);
    ssize_t (*write)(void *cookie, const char *from, size_t size);
    int (*seek)(void *cookie, off_t *offset, int from);
    int (*close)(void *cookie);
} cookie_io_functions_t;
FILE *fopencookie(void *cookie, const char *mode, cookie_io_functions_t functions);
#define BUFSIZ 1024
#define _IOFBF 0
#define _IOLBF 1
#define _IONBF 2
/* The stream keeps its own buffer. */
void setbuf(FILE *file, char *buffer);
int setvbuf(FILE *file, char *buffer, int mode, size_t size);
FILE *fmemopen(void *memory, size_t size, const char *mode);
int fileno(FILE *file);
int fclose(FILE *file);
int fflush(FILE *file);
size_t fread(void *to, size_t size, size_t count, FILE *file);
size_t fwrite(const void *from, size_t size, size_t count, FILE *file);
int fseek(FILE *file, long offset, int from);
long ftell(FILE *file);
int fseeko(FILE *file, off_t offset, int from);
off_t ftello(FILE *file);
void rewind(FILE *file);
int feof(FILE *file);
int ferror(FILE *file);
void clearerr(FILE *file);
int remove(const char *path);
int rename(const char *from, const char *to);
int renameat(int old_directory, const char *from, int new_directory, const char *to);

int fgetc(FILE *file);
int getc(FILE *file);
int ungetc(int c, FILE *file);
char *fgets(char *to, int size, FILE *file);
ssize_t getdelim(char **text, size_t *size, int until, FILE *file);
ssize_t getline(char **text, size_t *size, FILE *file);

int fputc(int c, FILE *file);
int putc(int c, FILE *file);
int putchar(int c);
int fputs(const char *text, FILE *file);
int puts(const char *text);
void perror(const char *what);

int printf(const char *format, ...) __attribute__((format(printf, 1, 2)));
int fprintf(FILE *file, const char *format, ...) __attribute__((format(printf, 2, 3)));
int dprintf(int file, const char *format, ...) __attribute__((format(printf, 2, 3)));
int snprintf(char *to, size_t size, const char *format, ...)
    __attribute__((format(printf, 3, 4)));
int sprintf(char *to, const char *format, ...) __attribute__((format(printf, 2, 3)));
int asprintf(char **result, const char *format, ...) __attribute__((format(printf, 2, 3)));
int vprintf(const char *format, va_list arguments);
int vdprintf(int file, const char *format, va_list arguments);
int vsprintf(char *to, const char *format, va_list arguments);
int vasprintf(char **result, const char *format, va_list arguments);
int vfprintf(FILE *file, const char *format, va_list arguments);
int vsnprintf(char *to, size_t size, const char *format, va_list arguments);
int sscanf(const char *from, const char *format, ...) __attribute__((format(scanf, 2, 3)));
int scanf(const char *format, ...) __attribute__((format(scanf, 1, 2)));
int fscanf(FILE *file, const char *format, ...) __attribute__((format(scanf, 2, 3)));
int vscanf(const char *format, va_list arguments);
int vfscanf(FILE *file, const char *format, va_list arguments);
int vsscanf(const char *from, const char *format, va_list arguments);

int getchar(void);
int getw(FILE *file);
int putw(int number, FILE *file);
void setbuffer(FILE *file, char *buffer, size_t size);
void setlinebuf(FILE *file);
typedef off_t fpos_t;
int fgetpos(FILE *file, fpos_t *position);
int fsetpos(FILE *file, const fpos_t *position);

#define L_tmpnam 20
#define TMP_MAX 10000
#define FILENAME_MAX 4096
#define FOPEN_MAX 1000
#define P_tmpdir "/tmp"
#define L_ctermid 20
char *tmpnam(char *to);
char *tempnam(const char *directory, const char *start);

/* There is no command line to run, so this always fails. */
FILE *popen(const char *command, const char *mode);
int pclose(FILE *file);

/* Every function takes the lock for as long as it runs. These two take it for longer, for
   all files. */
/* Old C++ still has it. */
#if defined(__cplusplus) && __cplusplus <= 201103L
char *gets(char *to);
#endif
void flockfile(FILE *file);
int ftrylockfile(FILE *file);
void funlockfile(FILE *file);
int getc_unlocked(FILE *file);
int fgetc_unlocked(FILE *file);
int getchar_unlocked(void);
int putc_unlocked(int c, FILE *file);
int fputc_unlocked(int c, FILE *file);
int putchar_unlocked(int c);
char *fgets_unlocked(char *to, int size, FILE *file);
int fputs_unlocked(const char *text, FILE *file);
size_t fread_unlocked(void *to, size_t size, size_t count, FILE *file);
size_t fwrite_unlocked(const void *from, size_t size, size_t count, FILE *file);
int fflush_unlocked(FILE *file);
int feof_unlocked(FILE *file);
int ferror_unlocked(FILE *file);
void clearerr_unlocked(FILE *file);
int fileno_unlocked(FILE *file);

#ifdef __cplusplus
}
#endif
