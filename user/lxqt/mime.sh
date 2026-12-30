#!/bin/sh
# Makes the list of file types in `files/` from that of shared-mime-info (this has 2.4, as in
# Ubuntu's package 2.4-5build3) and from `types.xml`. It needs `update-mime-database`:
#   ./mime.sh ~/Downloads/freedesktop.org.xml
set -eu
from=$(realpath "$1")
cd "$(dirname "$0")"
new=$(mktemp -d)
mkdir "$new/packages"
cp "$from" types.xml "$new/packages/"
update-mime-database "$new"
cat "$new/mime.cache" > files/usr/share/mime/mime.cache
rm -r "$new"
