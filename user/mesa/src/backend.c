/* GBM would load the part that knows a driver from a file. Here, it's in the program. */

#include <stdbool.h>
#include <stddef.h>

#include "gbm_backend_abi.h"

const struct gbm_backend *gbmint_get_backend(const struct gbm_core *core);

/* Anything but null, because nothing looks inside. */
static char backend;

void *mesa_open_backend(const char *name, const char *suffix, const char *const *variables,
                        const char *paths, bool warns) {
    return &backend;
}

int mesa_close_backend(void *library) { return 0; }

void *mesa_find_in_backend(void *library, const char *name) {
    return library == &backend ? (void *)gbmint_get_backend : NULL;
}
