#!/bin/sh
# Copies the source of the commands below from a release of toybox, with the headers
# that its own build makes on Linux. Replaces `source`.
#
#   ./import.sh ~/Downloads/toybox-0.8.15
set -eu

commands="basename cat chmod cksum clear cmp comm cp cut diff dirname du echo egrep env expand
    false fgrep file find grep head hexdump kill ls md5sum mkdir mv nl od paste printf pwd
    rev rm rmdir sed seq sha256sum sleep sort split stat strings tac tail tee test touch tr
    true truncate uname uniq wc wget yes"

here=$(cd "$(dirname "$0")" && pwd)
cd "$1"
make clean allnoconfig >/dev/null
for name in $commands toybox_float toybox_help toybox_help_dashdash; do
    name=$(echo "$name" | tr a-z A-Z)
    sed -i "s/^# CONFIG_$name is not set/CONFIG_$name=y/" .config
done
yes "" | make oldconfig >/dev/null
make >/dev/null

rm -rf "$here/source"
mkdir -p "$here/source/generated"
cp LICENSE main.c toys.h "$here/source"
cp -r lib "$here/source"
rm "$here/source/lib/password.c"
for name in config flags globals help newtoys tags; do
    cp "generated/$name.h" "$here/source/generated"
done
# `build.sh` lists the files that this configuration needs.
for file in $(grep -o 'toys/[a-z]*/[a-z0-9_]*\.c' generated/build.sh); do
    mkdir -p "$here/source/$(dirname "$file")"
    cp "$file" "$here/source/$file"
done
# With `user/mbedtls`, which this computer doesn't have as a library.
sed -i 's/^#define CFG_WGET_LIBTLS 0$/#define CFG_WGET_LIBTLS 1/
    s/^#define USE_WGET_LIBTLS(...)$/#define USE_WGET_LIBTLS(...) __VA_ARGS__/
    s/^#define SKIP_WGET_LIBTLS(...) __VA_ARGS__$/#define SKIP_WGET_LIBTLS(...)/' \
    "$here/source/generated/config.h"
