#!/usr/bin/env bash
# nix-prebuilt.sh write <tag> <assets dir>: prints nix/prebuilt.json, the release archives flake.nix fetches.
# nix-prebuilt.sh check <file>: downloads every archive the file names and compares its hash.
set -euo pipefail

sri() {
  local hex
  hex=$(sha256sum "$1" | cut -d' ' -f1 | tr a-f A-F)
  printf 'sha256-%s' "$(basenc --base16 -d <<<"$hex" | base64 -w0)"
}

case ${1:?} in
  write)
    tag=${2:?} assets=${3:?}
    repo=${GITHUB_REPOSITORY:?}
    json=$(jq -n --arg version "${tag#v}" '{version: $version, assets: {}}')
    for target in x86_64-linux aarch64-linux; do
      name=overbridge-$tag-$target.tar.gz
      hash=$(sri "$assets/$name")
      json=$(jq --arg target "$target" --arg url "https://github.com/$repo/releases/download/$tag/$name" --arg hash "$hash" \
        '.assets[$target] = {url: $url, hash: $hash}' <<<"$json")
    done
    printf '%s\n' "$json"
    ;;
  check)
    file=${2:?}
    tmp=$(mktemp)
    trap 'rm -f "$tmp"' EXIT
    # A failing jq inside a process substitution would read as "nothing to check".
    rows=$(jq -r '.assets[] | "\(.url) \(.hash)"' "$file")
    [ -n "$rows" ] || { echo "$file names no asset" >&2; exit 1; }
    while read -r url hash; do
      curl -fsSL --retry 3 --max-time 120 -o "$tmp" "$url"
      got=$(sri "$tmp")
      if [ "$got" != "$hash" ]; then
        echo "$url is $got, $file says $hash" >&2
        exit 1
      fi
    done <<<"$rows"
    ;;
  *)
    echo "usage: nix-prebuilt.sh write <tag> <assets dir> | check <file>" >&2
    exit 2
    ;;
esac
