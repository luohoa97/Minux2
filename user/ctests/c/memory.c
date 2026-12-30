/* Memory from the pool that all programs share. */
#include <malloc.h>
#include "tests.h"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>

#define MB ((size_t)1 << 20)

static int is_all(const unsigned char *block, size_t size, unsigned char byte) {
    for (size_t i = 0; i < size; i += 4096)
        if (block[i] != byte)
            return 0;
    return block[size - 1] == byte;
}

/* Returns how many blocks there were before the memory ran out. */
static int use_up(void **blocks, int count, size_t size) {
    for (int i = 0; i < count; i++) {
        blocks[i] = malloc(size);
        if (!blocks[i])
            return i;
        /* Every page is really there. */
        for (size_t at = 0; at < size; at += 4096)
            ((char *)blocks[i])[at] = 1;
    }
    return count;
}

int test_memory(void) {
    /* More than the computer has, but never at once. */
    for (int i = 0; i < 6; i++) {
        unsigned char *block = malloc(40 * MB);
        CHECK(block != NULL);
        if (!block)
            return failures;
        CHECK(is_all(block, 40 * MB, 0));
        memset(block, 0xaa, 40 * MB);
        free(block);
    }

    for (size_t size = 1; size < 10000; size *= 3) {
        unsigned char *block = malloc(size);
        CHECK(malloc_usable_size(block) >= size);
        memset(block, 1, malloc_usable_size(block));
        free(block);
    }
    CHECK(malloc_usable_size(NULL) == 0);

    static void *blocks[64];
    int first = use_up(blocks, 64, 4 * MB);
    CHECK(first > 16 && first < 64);
    /* What is left is enough for small things. */
    char *small = malloc(100);
    CHECK(small != NULL);
    free(small);
    for (int i = 0; i < first; i++)
        free(blocks[i]);
    int second = use_up(blocks, 64, 4 * MB);
    CHECK(second == first);
    for (int i = 0; i < second; i++)
        free(blocks[i]);

    /* Only a part of it goes back, and the rest stays. */
    char *map = mmap(NULL, 6 * MB, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    CHECK(map != MAP_FAILED);
    memset(map, 0x55, 6 * MB);
    CHECK(munmap(map + 2 * MB, 2 * MB) == 0);
    CHECK(is_all((unsigned char *)map, 2 * MB, 0x55));
    CHECK(is_all((unsigned char *)map + 4 * MB, 2 * MB, 0x55));
    CHECK(munmap(map, 2 * MB) == 0);
    CHECK(munmap(map + 4 * MB, 2 * MB) == 0);

    unsigned char *grows = malloc(MB);
    memset(grows, 0x33, MB);
    grows = realloc(grows, 20 * MB);
    CHECK(grows && is_all(grows, MB, 0x33));
    free(grows);
    return failures;
}
