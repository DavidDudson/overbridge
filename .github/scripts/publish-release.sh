#!/usr/bin/env bash
# publish-release.sh <tag> <assets dir> [gh release create flag]...
# Publishes the Linux assets as the release for <tag>. A tag can name several drafts: the others go first
# (gh uploads by tag), and this one is checked and published by id.
set -euo pipefail
tag=$1 assets=$2
shift 2
repo=${GITHUB_REPOSITORY:?}

release_ids() {
  gh api --paginate "repos/$repo/releases?per_page=100" --jq ".[] | select($1) | .id"
}

live=$(release_ids ".tag_name == \"$tag\" and (.draft | not)")
if [ -n "$live" ]; then
  echo "$tag is already published" >&2
  exit 1
fi

# A run stopped mid-upload leaves its draft, and publishing by tag could pick that one.
stale=$(release_ids ".tag_name == \"$tag\" and .draft")
for id in $stale; do
  gh api -X DELETE "repos/$repo/releases/$id"
done

# A draft has no tag: it goes public, and the tag appears, only once the Linux assets are attached.
url=$(gh release create "$tag" --repo "$repo" --draft "$@")
# The release list can trail a create by seconds.
id=
for try in 1 2 3 4 5 6 7 8; do
  id=$(release_ids ".html_url == \"$url\"")
  if [ -n "$id" ] || [ "$try" = 8 ]; then break; fi
  sleep "${RETRY_DELAY:-15}"
done
if [ -z "$id" ]; then
  echo "no release at $url" >&2
  exit 1
fi

# An asset upload can time out (HTTP 408), so retry it.
for try in 1 2 3; do
  if gh release upload "$tag" "$assets"/*.tar.gz "$assets"/*.sha256 --repo "$repo" --clobber; then break; fi
  if [ "$try" = 3 ]; then
    gh api -X DELETE "repos/$repo/releases/$id"
    exit 1
  fi
  sleep "${RETRY_DELAY:-15}"
done

attached=$(gh api "repos/$repo/releases/$id" --jq '.assets[] | select(.state == "uploaded") | .name')
for target in x86_64-linux aarch64-linux; do
  for name in "overbridge-$tag-$target.tar.gz" "overbridge-$tag-$target.tar.gz.sha256"; do
    if ! grep -qxF "$name" <<<"$attached"; then
      echo "release $id lacks $name" >&2
      exit 1
    fi
  done
done

gh api --silent -X PATCH "repos/$repo/releases/$id" -f tag_name="$tag" -F draft=false
