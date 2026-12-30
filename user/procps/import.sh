#!/bin/sh
# Copies the programs below from a release of procps-ng, unchanged, and has its own script look
# at Minux and make the settings. Replaces `source` and `generated`. Needs `cargo xtask sysroot`
# first.
#
#   ./import.sh ~/Downloads/procps-ng-4.0.8
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$here/../..
release=$(cd "$1" && pwd)
llvm=$(dirname "$(ls "$root"/target/llvm-*/*/bin/clang)")
curses=$(cd "$here/../ncurses/generated" && pwd)
build=$(mktemp -d)
trap 'rm -rf "$build"' EXIT

cd "$build"
# These can't be found out without running something.
export ac_cv_func_malloc_0_nonnull=yes ac_cv_func_realloc_0_nonnull=yes
"$release/configure" --host=x86_64-unknown-linux-musl \
    CC="$llvm/clang --config=$root/target/sysroot/etc/x86_64-unknown-minux.cfg" \
    AR="$llvm/llvm-ar" RANLIB="$llvm/llvm-ranlib" NCURSES_CFLAGS="-I$curses" \
    NCURSES_LIBS=-lncursesw --prefix=/usr --sysconfdir=/etc --disable-nls --disable-shared \
    --disable-numa --disable-pidwait

rm -rf "$here/source" "$here/generated"
mkdir -p "$here/source/src" "$here/source/library" "$here/generated"
cp config.h "$here/generated"
cd "$release"
cp COPYING COPYING.LIB "$here/source"
cp -r local library/include "$here/source"
mv "$here/source/include" "$here/source/library"
rm "$here/source/local/"*.am "$here/source/local/"*.in "$here/source/local/git-version-gen"
for name in capname devname escape meminfo namespace numa pids pwcache readproc signames sort \
    stat sysinfo uptime version wchan; do
    cp "library/$name.c" "$here/source/library"
done
cp src/free.c src/pgrep.c src/uptime.c "$here/source/src"
mkdir "$here/source/src/ps" "$here/source/src/top"
cp src/ps/*.[ch] "$here/source/src/ps"
cp src/top/*.[ch] "$here/source/src/top"
