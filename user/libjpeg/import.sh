#!/bin/sh
# Copies the library of libjpeg-turbo from its release, unchanged. Replaces `source` and
# `config`.
#
#   ./import.sh ~/Downloads/libjpeg-turbo-3.2.2
#
# This builds it for Linux first, in a new directory, to see which files it needs. For that
# it needs CMake.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
from=$(cd "$1" && pwd)
build=$(mktemp -d)
trap 'rm -rf "$build"' EXIT
cmake -S "$from" -B "$build" -DWITH_SIMD=0 -DWITH_TURBOJPEG=0 -DBUILD=0
make -C "$build" jpeg-static

rm -rf "$here/source" "$here/config"
mkdir -p "$here/source/src/wrapper" "$here/config"
cp "$build/jconfig.h" "$build/jconfigint.h" "$build/jversion.h" "$here/config"
cp "$from/LICENSE.md" "$from/README.ijg" "$here/source"
find "$build" -path '*jpeg-static.dir*' -name '*.o' | sed 's/.*\.dir\///; s/\.o$//' |
    while read -r file; do
        cp "$from/$file" "$here/source/$file"
        # What the files for each number of bits include.
        whole=$(echo "$file" | sed 's/wrapper\///; s/-[0-9]*\.c$/.c/')
        cp "$from/$whole" "$here/source/$whole"
    done
cp "$from"/src/*.h "$here/source/src"
for part in jccolext jdcolext jdcol565 jdmrgext jdmrg565 jstdhuff; do
    cp "$from/src/$part.c" "$here/source/src"
done
cd "$here/source/src"
rm -f cderror.h cdjpeg.h cmyk.h tjutil.h transupp.h turbojpeg.h
chmod -R u=rwX,go=rX "$here/source" "$here/config"
