#!/usr/bin/env bash
# Decide which CI areas a change touches. Reads changed paths on stdin, one per line, and prints
# `key=value` lines for $GITHUB_OUTPUT: rust, ts, nix, macos, gui (the GUI crates, their bench and what builds them).
#
# CI_FULL=true (pushes to main, an unreadable diff) turns every area on except macos, which only
# pull requests run. An empty path list means the diff could not be read, so it also runs everything.
# docs-only changes turn every area off; the lint jobs always run.
set -euo pipefail

full="${CI_FULL:-false}"
pr="${CI_PR:-false}"
rust=false ts=false nix=false gui=false n=0

while IFS= read -r p || [ -n "$p" ]; do
  [ -n "$p" ] || continue
  n=$((n + 1))
  case "$p" in
    .github/*|justfile) rust=true ts=true nix=true gui=true ;;
    # Read by xtask/tests/guide.rs, so it is Rust input, not prose.
    docs/rust-style.md) rust=true ;;
    # Rust and TypeScript both read proto/ (fixtures, native-tools.json) and the config schemas.
    proto/*|config.schema.json|overbridge.schema.json|overbridge.example.yml|overbridge.yml|test/fixtures/*) rust=true ts=true ;;
    # What the window builds from: its crates and the shared crates they link (a manifest there reaches nix too), the deny policy and the bench.
    crates/ob-gui*/Cargo.toml|crates/ob-terminal*/Cargo.toml|crates/ob-diff*/Cargo.toml|crates/ob-proto/Cargo.toml|crates/ob-section/Cargo.toml|crates/ob-units/Cargo.toml) rust=true nix=true gui=true ;;
    flake.nix|flake.lock|Cargo.lock|Cargo.toml|rust-toolchain.toml) rust=true nix=true gui=true ;;
    crates/*/Cargo.toml|xtask/Cargo.toml) rust=true nix=true ;;
    crates/ob-gui*|crates/ob-terminal*|crates/ob-diff*|crates/ob-proto/*|crates/ob-section/*|crates/ob-units/*|deny.gui.toml) rust=true gui=true ;;
    tools/gui-bench*) ts=true gui=true ;;
    crates/*|xtask/*|arch/*|.cargo/*|clippy.toml|clippy.core.toml|rustfmt.toml|taplo.toml|deny.toml) rust=true ;;
    src/*|test/*|tools/*|mods/*|plugin/*|plugin-review/*|.claude-plugin/*|package.json|bun.lock|bunfig.toml|tsconfig.json|oxlint.config.ts|.npmrc|.releaserc.json) ts=true ;;
    # Prose only. Matched after the source rules, since a * in a case pattern also matches a /.
    docs/*|*.md|LICENSE) ;;
    # Anything unrecognised: run everything rather than skip a gate by accident.
    *) rust=true ts=true nix=true gui=true ;;
  esac
done

if [ "$full" = true ] || [ "$n" -eq 0 ]; then rust=true ts=true nix=true gui=true; fi
macos=false
if [ "$pr" = true ] && [ "$ts" = true ]; then macos=true; fi

printf 'rust=%s\nts=%s\nnix=%s\nmacos=%s\ngui=%s\n' "$rust" "$ts" "$nix" "$macos" "$gui"
