#!/bin/bash
# Signs the programs in a directory that `cargo xtask prepare` filled, and pushes them to our
# repository of hatpaks. Only .github/workflows/hatpaks.yml runs this.
#
# Usage: publish-hatpaks.sh DIRECTORY
set -euo pipefail

prepared=$1
repository=luohoa97/hatpaks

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

# Someone may push there at the same time, and then this starts again from what they have.
for _ in 1 2 3; do
    rm -rf "$work/hatpaks"
    git clone --quiet --depth 1 "https://github.com/$repository" "$work/hatpaks"
    # Stops if another key signed the list that is there.
    cargo xtask publish "$work/hatpaks" "$work/key" --prepared "$prepared"
    cd "$work/hatpaks"
    git add --all
    new=$(git diff --cached --name-only --diff-filter=A -- '*.hatpak' | sed 's/\.hatpak$//' | paste -sd ' ')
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
