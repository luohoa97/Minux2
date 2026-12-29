/* Init starts programs without arguments, so the wallpaper is in the environment. */
#include <stdio.h>
#include <stdlib.h>

int swaybg_main(int count, char **arguments);

int main(void)
{
    char *image = getenv("WALLPAPER");
    if (!image) {
        fprintf(stderr, "WALLPAPER doesn't say which picture\n");
        return 1;
    }
    char *arguments[] = {"swaybg", "--image", image, "--mode", "fill", NULL};
    return swaybg_main(5, arguments);
}
