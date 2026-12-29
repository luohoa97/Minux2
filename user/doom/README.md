# Doom for Minux

`source/` has files from [doomgeneric](https://github.com/ozkl/doomgeneric), commit `e257a09527062bfb986b6e5e0780839b6cbd5b71`, without changes. They are under the GNU General Public License, version 2 or later, except `sha1.c`, which needs version 3 or later. Each file has its own notice.

`music/` has files from [Chocolate Doom](https://github.com/chocolate-doom/chocolate-doom) 3.1.1, without changes. They read Doom's songs, and imitate the OPL3 sound chip that plays them. Each file has its own notice, and all of them can be used under the GNU General Public License, version 3. `glue/newer.c` has what they expect from the rest of Chocolate Doom.

Left out are the parts for other systems, and the files without a notice. `glue/` and `src/` replace those, and are under Minux's own license.
