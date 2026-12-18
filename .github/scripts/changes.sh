#!/usr/bin/env bash
# Decide which CI areas a change touches. Reads changed paths on stdin, one per line, and prints
# `key=value` lines for $GITHUB_OUTPUT: rust, ts, nix, macos.
#
# CI_FULL=true (pushes to main, an unreadable diff) turns every area on except macos, which only
# pull requests run. An empty path list means the diff could not be read, so it also runs everything.
# docs-only changes turn every area off; the lint jobs always run.
set -euo pipefail

full="${CI_FULL:-false}"
pr="${CI_PR:-false}"
rust=false ts=false nix=false n=0

while IFS= read -r p || [ -n "$p" ]; do
  [ -n "$p" ] || continue
  n=$((n + 1))
  case "$p" in
    .github/*|justfile) rust=true ts=true nix=true ;;
    # Read by xtask/tests/guide.rs, so it is Rust input, not prose.
    docs/rust-style.md) rust=true ;;
    # Rust and TypeScript both read proto/ (fixtures, native-tools.json) and the config schemas.
    proto/*|config.schema.json|overbridge.schema.json|overbridge.example.yml|overbridge.yml|test/fixtures/*) rust=true ts=true ;;
    flake.nix|flake.lock|Cargo.lock|Cargo.toml|rust-toolchain.toml|crates/*/Cargo.toml|xtask/Cargo.toml) rust=true nix=true ;;
    crates/*|xtask/*|arch/*|.cargo/*|clippy.toml|clippy.core.toml|rustfmt.toml|taplo.toml|deny.toml) rust=true ;;
    src/*|test/*|tools/*|mods/*|plugin/*|plugin-review/*|.claude-plugin/*|package.json|bun.lock|bunfig.toml|tsconfig.json|oxlint.config.ts|.npmrc|.releaserc.json) ts=true ;;
    # Prose only. Matched after the source rules, since a * in a case pattern also matches a /.
    docs/*|*.md|LICENSE) ;;
    # Anything unrecognised: run everything rather than skip a gate by accident.
    *) rust=true ts=true nix=true ;;
  esac
done

if [ "$full" = true ] || [ "$n" -eq 0 ]; then rust=true ts=true nix=true; fi
macos=false
if [ "$pr" = true ] && [ "$ts" = true ]; then macos=true; fi

printf 'rust=%s\nts=%s\nnix=%s\nmacos=%s\n' "$rust" "$ts" "$nix" "$macos"
