#!/usr/bin/env bash
# Prints the Homebrew formula for a release from packaging/homebrew/overbridge.rb.in.
# Usage: render-formula.sh <version without v> <dir holding the release's .sha256 files>
set -euo pipefail

version="${1:?version}"
dir="${2:?checksum dir}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

sha() {
  local file="$dir/overbridge-v$version-$1.tar.gz.sha256" hash
  [ -f "$file" ] || { echo "render-formula: missing $file" >&2; exit 1; }
  hash=$(cut -d' ' -f1 "$file")
  [[ "$hash" =~ ^[0-9a-f]{64}$ ]] || { echo "render-formula: bad checksum in $file" >&2; exit 1; }
  printf '%s' "$hash"
}

sed \
  -e "s/@VERSION@/$version/g" \
  -e "s/@SHA_AARCH64_DARWIN@/$(sha aarch64-darwin)/" \
  -e "s/@SHA_AARCH64_LINUX@/$(sha aarch64-linux)/" \
  -e "s/@SHA_X86_64_LINUX@/$(sha x86_64-linux)/" \
  "$root/packaging/homebrew/overbridge.rb.in"
