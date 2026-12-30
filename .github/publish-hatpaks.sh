#!/bin/bash
# Signs the programs in a directory that `cargo xtask prepare` filled, and pushes them to our
# repository of hatpaks. Only .github/workflows/hatpaks.yml and chromium.yml run this.
#
# Usage: publish-hatpaks.sh DIRECTORY [PROGRAM]
# With a program, that one is unpacked in DIRECTORY/PROGRAM. It's too large for Git, so it goes
# into the release PROGRAM of this repository, and only its line in the list to the others.
set -euo pipefail

prepared=$1
program=${2:-}
repository=luohoa97/hatpaks

# This only runs when there is something to publish, so without any it got the wrong files.
if [ ! -e "$prepared/$program/about" ] && ! compgen -G "$prepared/*.tar" >/dev/null; then
    echo "::error::There are no programs in $prepared."
    exit 1
fi

missing=()
[ -n "$KEY" ] || missing+=(HATPAK_KEY)
[ -n "$DEPLOY_KEY" ] || missing+=(HATPAK_DEPLOY_KEY)
if [ ${#missing[@]} != 0 ]; then
    echo "::warning::No hatpak gets published, because the environment prebuilt has no secret ${missing[*]}."
    exit
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
printf '%s\n' "$KEY" >"$work/key"
printf '%s\n' "$DEPLOY_KEY" >"$work/deploy"
chmod 600 "$work/key" "$work/deploy"
unset KEY DEPLOY_KEY
# From https://api.github.com/meta, so that nobody else can say that they are GitHub.
echo "github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl" >"$work/hosts"
export GIT_SSH_COMMAND="ssh -F none -i $work/deploy -o IdentitiesOnly=yes -o UserKnownHostsFile=$work/hosts -o StrictHostKeyChecking=yes"

elsewhere=()
if [ -n "$program" ]; then
    version=$(sed -n 's/^version //p' "$prepared/$program/about")
    source=$program-$version-source.txt
    git clone --quiet --depth 1 "https://github.com/$repository" "$work/before"
    # Signing it again would make another file than the one in the list.
    if [ -e "$work/before/$source" ]; then
        echo "$program $version is online already."
        exit
    fi
    cargo xtask hatpak "$prepared/$program" "$work/key"
    gh release upload "$program" "$prepared/$program-$version.hatpak" --clobber
    elsewhere=(--elsewhere "$prepared" "https://github.com/$GITHUB_REPOSITORY/releases/download/$program")
fi

# Someone may push there at the same time, and then this starts again from what they have.
for _ in 1 2 3; do
    rm -rf "$work/hatpaks"
    git clone --quiet --depth 1 "https://github.com/$repository" "$work/hatpaks"
    # Stops if another key signed the list that is there.
    cargo xtask publish "$work/hatpaks" "$work/key" --prepared "$prepared" "${elsewhere[@]}"
    if [ -n "$program" ]; then
        echo "$program $version is built from https://github.com/$GITHUB_REPOSITORY/tree/$GITHUB_SHA/user/$program" >"$work/hatpaks/$source"
    fi
    cd "$work/hatpaks"
    git add --all
    new=$(git diff --cached --name-only --diff-filter=A -- '*-source.txt' | sed 's/-source\.txt$//' | paste -sd ' ')
    if [ -z "$new" ]; then
        echo "Nothing is new."
        exit
    fi
    git -c user.name="github-actions[bot]" \
        -c user.email="41898282+github-actions[bot]@users.noreply.github.com" \
        commit --quiet -m "Add ${new// /, }" -m "Built from https://github.com/$GITHUB_REPOSITORY/tree/$GITHUB_SHA"
    if git push "git@github.com:$repository" HEAD:main; then
        echo "Published: $new" | tee -a "$GITHUB_STEP_SUMMARY"
        exit
    fi
    cd "$OLDPWD"
done
echo "::error::Pushing to $repository failed."
exit 1
