/* Programs can ask the terminal for the title of its window, and it types the answer. Any
 * program can also choose that title, so this would let them type what they want. */

struct window;

const char *minux_no_title(struct window *window);

const char *minux_no_title(struct window *window)
{
    (void)window;
    return "";
}
