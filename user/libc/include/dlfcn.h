/* Part of Minux's C library. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

#define RTLD_LAZY 1
#define RTLD_NOW 2
#define RTLD_NOLOAD 4
#define RTLD_GLOBAL 0x100
#define RTLD_LOCAL 0
#define RTLD_DEFAULT ((void *)0)

/* Loads a shared library from /usr/lib or the program's own files, see `libraries.rs`. The
 * program must have been linked with -Wl,--export-dynamic or with some shared library. */
void *dlopen(const char *path, int flags);
void *dlsym(void *library, const char *name);
int dlclose(void *library);
char *dlerror(void);

typedef struct {
    const char *dli_fname;
    void *dli_fbase;
    const char *dli_sname;
    void *dli_saddr;
} Dl_info;

/* Only knows shared libraries. */
int dladdr(const void *address, Dl_info *result);

#ifdef __cplusplus
}
#endif
