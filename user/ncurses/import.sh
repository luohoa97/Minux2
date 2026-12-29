#!/bin/sh
# Copies the library `ncursesw` from a release of ncurses, unchanged, and has its own scripts
# make the rest. Replaces `source` and `generated`. Needs `cargo xtask sysroot` first, and
# `gcc`, `make`, `awk`, `tic` and `infocmp`.
#
#   ./import.sh ~/Downloads/ncurses-6.6
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$here/../..
release=$(cd "$1" && pwd)
llvm=$(dirname "$(ls "$root"/target/llvm-*/*/bin/clang)")
build=$(mktemp -d)
trap 'rm -rf "$build"' EXIT

cd "$build"
# There is no list of terminals on Minux, so the library has those that matter built in.
cf_cv_mbstate_t=yes "$release/configure" --host=x86_64-unknown-linux-musl \
    CC="$llvm/clang --config=$root/target/sysroot/etc/x86_64-unknown-minux.cfg" \
    AR="$llvm/llvm-ar" RANLIB="$llvm/llvm-ranlib" --with-build-cc=gcc --prefix=/usr \
    --without-ada --without-cxx --without-cxx-binding --without-manpages --without-progs \
    --without-tests --without-debug --without-shared --without-gpm --without-dlsym \
    --disable-database --disable-home-terminfo --disable-db-install --enable-overwrite \
    --enable-widec --with-fallbacks=xterm-256color,xterm,linux,vt100,dumb \
    --with-tic-path="$(command -v tic)" --with-infocmp-path="$(command -v infocmp)"
make -j"$(nproc)" -C include
make -j"$(nproc)" -C ncurses

rm -rf "$here/source" "$here/generated"
mkdir -p "$here/source/include" "$here/generated"
# Some of these say where they were made.
make_generic() {
    sed "s|$release/||g; s|$build/||g" "$1" > "$here/generated/$(basename "$1")"
}
cp "$release/COPYING" "$here/source"
cp "$release"/include/*.h "$release/include/capdefaults.c" "$here/source/include"
for name in config curses hashsize ncurses_cfg ncurses_def ncurses_dll parametrized term \
    termcap unctrl; do
    make_generic "include/$name.h"
done
make_generic ncurses/init_keytry.h
cd "$release/ncurses"
# Only what the library consists of, and not its tests or other systems.
find . -name '*.[ch]' | while read -r file; do
    name=$(basename "$file" .c)
    if [ "$name" = "$(basename "$file")" ] || [ -e "$build/objects/$name.o" ]; then
        mkdir -p "$here/source/ncurses/$(dirname "$file")"
        cp "$file" "$here/source/ncurses/$file"
    fi
done
for file in "$build"/ncurses/*.c; do
    if [ -e "$build/objects/$(basename "$file" .c).o" ]; then
        make_generic "$file"
    fi
done
