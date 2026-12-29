/* The terminal's own colors are those of old screens, where normal text is grey and blue
 * is almost black. It has no setting for them, so this changes its table before it starts. */

struct color {
    double r, g, b, a;
};

/* The start of a `struct color_scheme`. */
extern struct color DEFAULT_COLORS[16];

void minux_set_colors(void);

void minux_set_colors(void)
{
    DEFAULT_COLORS[1] = (struct color){0.88, 0.30, 0.30, 1};
    DEFAULT_COLORS[2] = (struct color){0.35, 0.78, 0.35, 1};
    DEFAULT_COLORS[3] = (struct color){0.85, 0.60, 0.25, 1};
    DEFAULT_COLORS[4] = (struct color){0.40, 0.60, 1.00, 1};
    DEFAULT_COLORS[5] = (struct color){0.80, 0.45, 0.85, 1};
    DEFAULT_COLORS[6] = (struct color){0.30, 0.78, 0.80, 1};
    /* Normal text. */
    DEFAULT_COLORS[7] = (struct color){0.92, 0.92, 0.92, 1};
    DEFAULT_COLORS[8] = (struct color){0.55, 0.58, 0.60, 1};
    DEFAULT_COLORS[12] = (struct color){0.60, 0.75, 1.00, 1};
}
