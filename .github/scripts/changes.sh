#!/usr/bin/env bash
# Decide which CI areas a change touches. Reads changed paths on stdin, one per line, and prints
# `key=value` lines for $GITHUB_OUTPUT: rust, nix, gui (the GUI crates, their bench and what builds them), site (the docs site and what builds it).
#
# CI_FULL=true (pushes to main, an unreadable diff) turns every area on.
# So does an empty path list: the diff could not be read.
# docs-only changes turn every area off; the lint jobs always run.
set -euo pipefail

full="${CI_FULL:-false}"
rust=false nix=false gui=false site=false budget=false n=0

while IFS= read -r p || [ -n "$p" ]; do
  [ -n "$p" ] || continue
  n=$((n + 1))
  case "$p" in
    # A Rust test reads it for the generated pages' sources.
    site/scripts/gen-reference.sh|site/scripts/changelog-pages.sh) rust=true site=true ;;
    # Read by crates/ob-migrate/tests/guides.rs.
    site/content/migrations/*) rust=true site=true ;;
    site/*) site=true ;;
    .github/*|justfile) rust=true gui=true site=true budget=true ;;
    # Read by xtask/tests/guide.rs, so it is Rust input, not prose.
    docs/rust-style.md) rust=true ;;
    # The config contract test reads the manual, and the docs site renders it and the other generated docs.
    docs/manual.md) rust=true site=true ;;
    docs/config-sections-reference.md|docs/stats-export.md) site=true ;;
    # Rust test data that generated docs pages are also built from.
    crates/ob-gui/tests/fixtures/gui-keys.json) rust=true gui=true site=true ;;
    proto/native-tools.json|crates/ob-cli/tests/golden/help.txt|crates/ob-cli/tests/golden/env-vars.md|crates/ob-cli/src/env_vars.rs) rust=true site=true ;;
    # proto/ (fixtures) and the config schemas are Rust input.
    proto/*|config.schema.json|overbridge.schema.json|overbridge.example.yml|overbridge.yml) rust=true ;;
    # What the window builds from: its crates and the shared crates they link, and the deny policy.
    crates/ob-chat/Cargo.toml|crates/ob-gui*/Cargo.toml|crates/ob-terminal*/Cargo.toml|crates/ob-diff*/Cargo.toml|crates/ob-proto/Cargo.toml|crates/ob-section/Cargo.toml|crates/ob-units/Cargo.toml|crates/ob-syntax/Cargo.toml|crates/ob-lang/Cargo.toml|crates/ob-provider/Cargo.toml|crates/ob-provider-rust*/Cargo.toml|crates/ob-provider-typescript*/Cargo.toml|crates/ob-provider-languages*/Cargo.toml) rust=true gui=true budget=true ;;
    # Only the flake and the toolchain reach nix on a pull request: the build is slow, and pushes to main run it.
    flake.nix|flake.lock) rust=true nix=true gui=true site=true ;;
    rust-toolchain.toml) rust=true nix=true gui=true budget=true ;;
    Cargo.lock|Cargo.toml) rust=true gui=true budget=true ;;
    crates/*/Cargo.toml|xtask/Cargo.toml) rust=true budget=true ;;
    arch/budget.toml) rust=true budget=true ;;
    crates/ob-chat/*|crates/ob-gui*|crates/ob-terminal*|crates/ob-diff*|crates/ob-proto/*|crates/ob-section/*|crates/ob-units/*|crates/ob-syntax/*|crates/ob-lang/*|crates/ob-provider/*|crates/ob-provider-rust*|crates/ob-provider-typescript*|crates/ob-provider-languages*|deny.gui.toml) rust=true gui=true ;;
    xtask/src/budget*|.cargo/*) rust=true budget=true ;;
    crates/*|xtask/*|arch/*|.cargo/*|.config/*|clippy.toml|clippy.core.toml|rustfmt.toml|taplo.toml|deny.toml) rust=true ;;
    # The skills reference page is built from each skill's front matter.
    plugin/skills/*|plugin-review/skills/*) rust=true site=true ;;
    plugin/*|plugin-review/*|.claude-plugin/*|mods/*|.releaserc.json) rust=true ;;
    # The binary embeds the changelog entries.
    changelog/*) rust=true site=true ;;
    # Prose only. Matched after the source rules, since a * in a case pattern also matches a /.
    docs/*|*.md|LICENSE) ;;
    # The formula template: checked by .github/workflows/homebrew.yml, not by a Rust gate.
    packaging/homebrew/*) ;;
    # Built into Overbridge.app by the macOS window job; a Rust test runs its launcher.
    packaging/macos/*) rust=true gui=true ;;
    # Anything unrecognised runs every gate.
    *) rust=true gui=true site=true budget=true ;;
  esac
done

if [ "$full" = true ] || [ "$n" -eq 0 ]; then rust=true nix=true gui=true site=true budget=true; fi

printf 'rust=%s\nnix=%s\ngui=%s\nsite=%s\nbudget=%s\n' "$rust" "$nix" "$gui" "$site" "$budget"
