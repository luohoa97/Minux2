# musl

Parts of [musl](https://musl.libc.org) 1.2.5, and 1.2.6 for `source/network/dn_*.c` and `ns_parse.c`, unchanged, under the licenses in [COPYRIGHT](COPYRIGHT): those that only compute, such as `math.h`, `printf` and `scanf`, regular expressions, UTF-8, dates, and searching. What touches the system is written in Rust, in `../src`.

`glue` has what these parts need from the rest of musl, and functions that only put others together. `../include` has the headers, some of them musl's too. musl's files that look into a `FILE` get one of their own there, as `glue/stdio_impl.h` explains.

For `sqrt`, `fabs` and `lrint`, `source/math` has the versions for x86-64.
