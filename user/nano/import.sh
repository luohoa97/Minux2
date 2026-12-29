#!/bin/sh
# Copies nano from a release, unchanged, and has its own scripts look at Minux and make the
# headers. Replaces `source`, `generated` and the syntax files in `image/`. Needs
# `cargo xtask sysroot` first, and `make`.
#
#   ./import.sh ~/Downloads/nano-9.4
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$here/../..
release=$(cd "$1" && pwd)
llvm=$(dirname "$(ls "$root"/target/llvm-*/*/bin/clang)")
curses=$(cd "$here/../ncurses/generated" && pwd)
build=$(mktemp -d)
trap 'rm -rf "$build"' EXIT

cd "$build"
# These can't be found out without running something. `printf` and the wide characters come
# from musl.
export gl_cv_onwards_func___fseterr=yes gl_cv_func_printf_directive_b=yes \
    gl_cv_func_printf_directive_lc=yes gl_cv_func_printf_enomem=yes \
    gl_cv_func_printf_sizes_c23=yes gl_cv_func_memchr_works=yes \
    gl_cv_func_fstatat_null_file=yes gl_cv_func_futimens_works=yes \
    gl_cv_func_getopt_gnu=yes gl_cv_func_getlogin_r_works=yes \
    gl_cv_func_mbrtowc_stores_incomplete=no gl_cv_func_mbrtowc_C_locale_sans_EILSEQ=yes \
    gl_cv_func_mbrtoc32_utf8_locale_works=yes gl_cv_func_mbrtoc32_C_locale_sans_EILSEQ=yes \
    gl_cv_func_fcntl_f_dupfd_cloexec=yes
# The library isn't built yet, but it has these.
for name in wget_wch use_default_colors set_escdelay key_defined; do
    export "ac_cv_lib_ncursesw_$name=yes"
done
# Nothing can start a program with `fork`, so there is no speller and the like.
"$release/configure" --host=x86_64-unknown-linux-musl \
    CC="$llvm/clang --config=$root/target/sysroot/etc/x86_64-unknown-minux.cfg" \
    AR="$llvm/llvm-ar" RANLIB="$llvm/llvm-ranlib" CPPFLAGS="-I$curses" \
    NCURSESW_CFLAGS="-I$curses" NCURSESW_LIBS=-lncursesw --prefix=/usr --sysconfdir=/etc \
    --disable-nls --disable-libmagic --enable-utf8 --disable-speller --disable-formatter \
    --disable-linter
make -j"$(nproc)" -C lib
make -C src revision.h

rm -rf "$here/source" "$here/generated"
mkdir -p "$here/source/src" "$here/source/lib" "$here/generated/src"
cp "$release/COPYING" "$here/source"
cp "$release"/src/*.[ch] "$here/source/src"
cp config.h "$here/generated"
cp src/revision.h "$here/generated/src"
(cd lib && find . -name '*.h') | while read -r file; do
    mkdir -p "$here/generated/lib/$(dirname "$file")"
    cp "lib/$file" "$here/generated/lib/$file"
done
# Of the library that comes with it, only what Minux needs.
cat lib/.deps/*.Po lib/*/.deps/*.Po | tr ' ' '\n' | sed -n "s|^$release/lib/||p" |
    grep '\.[ch]$' | sort -u | while read -r file; do
    mkdir -p "$here/source/lib/$(dirname "$file")"
    cp "$release/lib/$file" "$here/source/lib/$file"
done
# What to compile, and not only include.
find lib -name '*.o' | sed 's|libgnu_a-||; s|\.o$|.c|' | sort > "$here/generated/files"

rm -rf "$root/image/usr/share/nano"
mkdir -p "$root/image/usr/share/nano/extra"
cp "$release"/syntax/*.nanorc "$root/image/usr/share/nano"
cp "$release"/syntax/extra/*.nanorc "$root/image/usr/share/nano/extra"
