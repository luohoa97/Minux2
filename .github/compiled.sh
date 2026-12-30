#!/bin/bash
# Keeps what a group compiled, so that the next build only compiles what changed. It's an
# artifact, because all of GitHub's caches together only get 10 GB, and KDE alone needs 5:
# they pushed each other out, and then KDE started from nothing.
#
# find GROUP: prints `id=` and `run=` of the newest one from `main`, if there is any.
# pack FILE, unpack FILE: does it for `target`.
# tidy GROUP: deletes all but the newest two. A build may be downloading the older one.
set -euo pipefail

# Anyone can start a workflow with a pull request, and that can make artifacts with any
# name. Only those from this repository's own branch count.
list() {
    gh api "repos/$GH_REPO/actions/artifacts?name=compiled-$1&per_page=100" --jq '
        [.artifacts[] | select((.expired | not)
            and .workflow_run.head_branch == "'"${BRANCH:-main}"'"
            and .workflow_run.head_repository_id == .workflow_run.repository_id)]
        | sort_by(.created_at) | reverse | .[] | "\(.id) \(.workflow_run.id)"'
}

case $1 in
find)
    all=$(list "$2")
    read -r id run <<< "${all%%$'\n'*}" || true
    echo "id=$id"
    echo "run=$run"
    ;;
pack)
    # Everything except for what Cargo compiles, which is quick, and what isn't needed
    # here. Ninja compares times, so they have to be exact.
    tar -C target --format=posix -cf - \
        --exclude=./debug --exclude=./release --exclude=./x86_64-unknown-none \
        --exclude=./images --exclude='./prebuilt*' --exclude='./blood-*' \
        --exclude='./freedoom-*' . | zstd -T0 --long=30 -q -f -o "$2"
    ls -lh "$2"
    ;;
unpack)
    mkdir -p target
    zstd -dc --long=30 "$2" | tar -C target -xf -
    rm "$2"
    ;;
tidy)
    list "$2" | tail -n +3 | while read -r id _; do
        gh api -X DELETE "repos/$GH_REPO/actions/artifacts/$id"
    done
    ;;
esac
