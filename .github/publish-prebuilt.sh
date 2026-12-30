#!/bin/bash
# Signs the builds in a directory and puts them into the release `prebuilt`, with the
# sources in the release `prebuilt-sources`. Only .github/workflows/prebuilt.yml runs this.
#
# Usage: publish-prebuilt.sh DIRECTORY
# There, GROUP/build/ has an archive and GROUP/sources/ what it was made from.
set -euo pipefail

directory=$1
# How many builds of each group stay. Those who are further behind compile.
keep=15

shopt -s nullglob
archives=("$directory"/*/build/*.tar.xz)
if [ ${#archives[@]} = 0 ]; then
    echo "Nothing is new."
    exit
fi
if [ -z "$KEY" ]; then
    echo "::warning::There is no secret PREBUILT_KEY in the environment prebuilt, so nothing gets published."
    exit
fi

assets() {
    gh api --paginate "repos/{owner}/{repo}/releases/tags/$1" --jq '.id' |
        xargs -I{} gh api --paginate "repos/{owner}/{repo}/releases/{}/assets?per_page=100" --jq ".[] | $2"
}

release() {
    gh release view "$1" >/dev/null 2>&1 ||
        gh release create "$1" --latest=false --target "$GITHUB_SHA" --title "$2" --notes "$3" ||
        # Another group may have been quicker.
        gh release view "$1" >/dev/null
}

release prebuilt-sources "Sources of the finished builds" \
    "What the builds in the release [prebuilt](../../releases/tag/prebuilt) are made from, as others published it. The first part of each name is the start of the file's SHA-256. What Minux changes in them, and how they get built, is in this repository, at the commit that each build names in its \`COMMIT\` file."
release prebuilt "Finished builds" \
    "KDE, LXQt with its programs, and GTK for Minux, so that \`cargo xtask\` doesn't have to compile them. It downloads and checks these on its own. A \`.near\` file says for which newer headers of the C library a build can be used too. Each archive has a list of its sources in \`SOURCES\`, and the commit of this repository in \`COMMIT\`. The sources are in the release [prebuilt-sources](../../releases/tag/prebuilt-sources). [The README](../../#license) says which licenses the programs have, and the texts are in the sources."

private=$(mktemp)
trap 'rm -f "$private"' EXIT
printf '%s\n' "$KEY" >"$private"

there=$(assets prebuilt-sources .name)
for source in "$directory"/*/sources/*; do
    name=$(basename "$source")
    # Each archive has its own copy of this one.
    [ "$name" = list ] && continue
    if ! grep -qxF "$name" <<<"$there"; then
        # Without --clobber, because another group may upload the same one right now.
        gh release upload prebuilt-sources "$source" ||
            assets prebuilt-sources 'select(.state == "uploaded") | .name' | grep -qxF "$name" ||
            { sleep 60; assets prebuilt-sources 'select(.state == "uploaded") | .name' | grep -qxF "$name"; }
        there+=$'\n'$name
    fi
done

for archive in "${archives[@]}"; do
    signature=$(cargo xtask prebuilt sign "$archive" "$private" | tail -1)
    # Whoever sees the signature can count on the rest.
    gh release upload prebuilt "$archive" --clobber
    gh release upload prebuilt "$signature" --clobber
done
# These point to the builds above, so they come last.
for near in "$directory"/*/build/*.near; do
    cargo xtask prebuilt sign "$near" "$private"
    gh release upload prebuilt "$near" --clobber
done

for group in kde hatpaks lxqt gtk; do
    assets prebuilt '"\(.created_at) \(.name)"' | { grep " $group-.*\.sig$" || true; } |
        sort -r | tail -n +$((keep + 1)) | cut -d' ' -f2 |
        while read -r signature; do
            gh release delete-asset prebuilt "$signature" --yes
            gh release delete-asset prebuilt "${signature%.sig}.tar.xz" --yes
        done
    assets prebuilt '"\(.created_at) \(.name)"' | { grep " $group-.*\.near$" || true; } |
        sort -r | tail -n +$((keep + 1)) | cut -d' ' -f2 |
        while read -r near; do
            gh release delete-asset prebuilt "$near" --yes
        done
done
