#!/bin/sh
# Copies the library, `tar` and `unzip` from a release of libarchive, unchanged. Replaces
# `source`.
#
#   ./import.sh ~/Downloads/libarchive-3.8.9
set -eu

here=$(cd "$(dirname "$0")" && pwd)
cd "$1"
rm -rf "$here/source"
# Not what is only for Windows, other access lists or tests.
{ echo COPYING; find libarchive libarchive_fe tar unzip -name '*.[ch]'; } |
    grep -v -e /test/ -e windows -e disk_acl -e bhfi -e config_freebsd | while read -r file; do
    mkdir -p "$here/source/$(dirname "$file")"
    cp "$file" "$here/source/$file"
done
