#!/bin/sh
# Copies the source from a release of tree, unchanged. Replaces `source`.
#
#   ./import.sh ~/Downloads/tree-2.3.2
set -eu

here=$(cd "$(dirname "$0")" && pwd)
cd "$1"
rm -rf "$here/source"
mkdir "$here/source"
cp LICENSE ./*.c ./*.h "$here/source"
