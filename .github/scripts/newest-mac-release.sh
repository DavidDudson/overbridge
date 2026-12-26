#!/usr/bin/env bash
set -euo pipefail

gh api "repos/${GITHUB_REPOSITORY:?}/releases?per_page=100" --jq '[.[]
  | select((.draft or .prerelease) | not)
  | select([.assets[].name | select(contains("-aarch64-darwin.tar.gz"))] | length == 2)
  | .tag_name][0] // error("no release has a Mac asset")'
