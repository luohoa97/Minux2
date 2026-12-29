#!/bin/sh
# Copies the parts of Mbed TLS that a client needs from a release, unchanged. Replaces
# `source`. The releases with "LTS" get security fixes for three years.
#
#   ./import.sh ~/Downloads/mbedtls-4.1.1
set -eu

here=$(cd "$(dirname "$0")" && pwd)
cd "$1"
rm -rf "$here/source"
copy() {
    for file in "$@"; do
        mkdir -p "$here/source/$(dirname "$file")"
        cp "$file" "$here/source/$file"
    done
}

copy LICENSE tf-psa-crypto/LICENSE
copy $(find include library tf-psa-crypto/include tf-psa-crypto/core \
    tf-psa-crypto/dispatch tf-psa-crypto/platform tf-psa-crypto/utilities \
    tf-psa-crypto/extras tf-psa-crypto/drivers/builtin -name '*.[ch]')
# Headers mention the other drivers, which this doesn't use.
copy $(find tf-psa-crypto/drivers -path '*builtin*' -prune -o -path '*mldsa-native*' -prune \
    -o -name '*.h' -print)
