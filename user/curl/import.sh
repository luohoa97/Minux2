#!/bin/sh
# Copies the library and the command of curl from a release, unchanged. Replaces `source`.
#
#   ./import.sh ~/Downloads/curl-8.24.0
set -eu

here=$(cd "$(dirname "$0")" && pwd)
cd "$1"
rm -rf "$here/source"
{ echo COPYING; find include lib src -name '*.[ch]'; } | while read -r file; do
    mkdir -p "$here/source/$(dirname "$file")"
    cp "$file" "$here/source/$file"
done
