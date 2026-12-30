#!/bin/bash
# Signs an image of a system and pushes it to GitHub's registry. Only
# .github/workflows/image.yml runs this.
#
# Usage: publish-image.sh FILE.tar OWNER NAME
set -euo pipefail

file=$1
owner=$2
name=$3
image=ghcr.io/$owner/$name
# How many versions stay.
keep=15

if [ -z "$KEY" ]; then
    echo "::warning::There is no secret SYSTEM_KEY in the environment prebuilt, so no image gets published."
    exit
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
(umask 077 && printf '%s\n' "$KEY" >"$work/key")
unset KEY
export REGISTRY_AUTH_FILE=$work/login
skopeo login ghcr.io --username "$owner" --password-stdin <<<"$GH_TOKEN"

# Disks go by when an image was signed, so an older commit must not come after a newer one,
# and the same one again would look like an update.
# Before the first image, there is no list.
tags=$(skopeo list-tags --retry-times 3 "docker://$image" | jq -r '.Tags[]') ||
    echo "::warning::Can't list the versions of $image. That's fine if this is the first."
for tag in $tags; do
    if git merge-base --is-ancestor "$COMMIT" "$tag" 2>/dev/null; then
        echo "::notice::There is already an image of $tag, which is the same commit or newer."
        exit
    fi
done

cargo xtask sign "$file" "$work/key" --to "$work/signed.tar"
rm "$work/key"

# First under the name of its commit. Whoever sees `latest` can count on the rest.
# Reading it as an `oci-archive` only works for root.
skopeo copy --retry-times 3 --format oci --dest-compress-format gzip "docker-archive:$work/signed.tar" "docker://$image:$COMMIT"
skopeo copy --retry-times 3 "docker://$image:$COMMIT" "docker://$image:latest"
echo "Published $image:$COMMIT" | tee -a "$GITHUB_STEP_SUMMARY"

# A new package is private until its owner changes that.
if ! REGISTRY_AUTH_FILE=$work/nobody skopeo inspect --raw "docker://$image:latest" >/dev/null 2>&1; then
    echo "::warning::Nobody can get $image yet. Make it public: https://github.com/users/$owner/packages/container/$name/settings"
fi

old=$(gh api --paginate "users/$owner/packages/container/$name/versions?per_page=100" \
    --jq '.[] | "\(.created_at) \(.id)"' | sort -r | tail -n +$((keep + 1)) | cut -d' ' -f2) || old=
for id in $old; do
    gh api -X DELETE "users/$owner/packages/container/$name/versions/$id" ||
        echo "::warning::Can't delete the old version $id of $image."
done
