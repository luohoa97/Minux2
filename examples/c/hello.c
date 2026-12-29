/* An ordinary program. Nothing in here is special for Minux, and it also runs on Linux. */

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static int by_length(const void *a, const void *b)
{
    const char *one = *(char *const *)a, *other = *(char *const *)b;
    return (int)strlen(one) - (int)strlen(other);
}

int main(int count, char **arguments)
{
    const char *home = getenv("HOME");
    time_t now = time(NULL);
    char date[32];

    if (count < 2) {
        fprintf(stderr, "usage: %s WORD...\n", arguments[0]);
        return EXIT_FAILURE;
    }
    qsort(arguments + 1, count - 1, sizeof *arguments, by_length);
    printf("From the shortest to the longest:");
    for (int i = 1; i < count; i++)
        printf(" %s", arguments[i]);
    printf("\nThe square root of %d is %.4f.\n", count - 1, sqrt(count - 1));
    strftime(date, sizeof date, "%Y-%m-%d", gmtime(&now));
    printf("It's %s, and home is %s.\n", date, home ? home : "nowhere");
    return EXIT_SUCCESS;
}
