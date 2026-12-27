#!/usr/bin/env bash
# Writes a page per changelog/*.md entry, stamped with the first release whose tag holds it, or "unreleased".
# Also writes the releases those pages name, newest first, as a JSON array.
# Usage: changelog-pages.sh <repo-root> <out-dir> <releases-json>
set -euo pipefail

root=$1
out=$2
releases=$3
mkdir -p "$out"
find "$out" -name '*.md' ! -name _index.md -delete

for f in "$root"/changelog/*.md; do
  name=${f##*/}
  version=
  if ! grep -q '^version = ' "$f"; then
    added=$(git -C "$root" log --diff-filter=A --format=%H -- "changelog/$name" | tail -n 1)
    if [ -n "$added" ]; then
      version=$(git -C "$root" tag --contains "$added" --list 'v[0-9]*' | sed '/-/d' | sort -V | sed -n 1p)
    fi
    version=${version#v}
    version=${version:-unreleased}
  fi
  # the description doubles as the body, so the entry page and the feed say something
  awk -v version="$version" '
    { print }
    /^\[extra\]$/ && version != "" { printf "version = \"%s\"\n", version }
    /^description = "/ { said = substr($0, 16, length($0) - 16) }
    /^\+\+\+$/ && ++fence == 2 { print ""; gsub(/\\"/, "\"", said); print said }
  ' "$f" > "$out/$name"
done

# "unreleased" sorts above every version
sed -n 's/^version = "\(.*\)"$/\1/p' "$out"/*.md | sed 's/^unreleased$/999999/' | sort -rVu |
  sed 's/^999999$/unreleased/; s/.*/"&"/' | paste -sd, | sed 's/.*/[&]/' > "$releases"
