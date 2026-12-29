#!/bin/sh
# Copies the library from a release of XZ Utils, unchanged. Replaces `source`.
#
#   ./import.sh ~/Downloads/xz-5.8.5
set -eu

here=$(cd "$(dirname "$0")" && pwd)
cd "$1"
rm -rf "$here/source"
# Not its programs, which make tables that are there already, or what is for other computers.
{ echo COPYING; echo COPYING.0BSD; find src/liblzma src/common -name '*.[ch]'; } |
    grep -v -e tablegen -e _small -e w32 -e outqueue -e _mt -e hardware_cputhreads |
    while read -r file; do
        mkdir -p "$here/source/$(dirname "$file")"
        cp "$file" "$here/source/$file"
    done
