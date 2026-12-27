#!/usr/bin/env bash
# Runs every Rust gate against xtask/fixtures/bad-crate in a scratch workspace that reuses the root
# lint, format and deny config, and fails unless each gate rejects it. The fixture is not a member
# of the real workspace, so the clean tree stays green.
set -euo pipefail

root="$(git rev-parse --show-toplevel)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

cp "$root"/{rustfmt.toml,clippy.toml,deny.toml,taplo.toml,rust-toolchain.toml} "$scratch"/
mkdir -p "$scratch/crates"
cp -R "$root/xtask/fixtures/bad-crate" "$scratch/crates/bad-crate"
mv "$scratch/crates/bad-crate/Cargo.toml.fixture" "$scratch/crates/bad-crate/Cargo.toml"
mv "$scratch/crates/bad-crate/openssl/Cargo.toml.fixture" "$scratch/crates/bad-crate/openssl/Cargo.toml"
sed 's#^members = .*#members = ["crates/bad-crate"]#' "$root/Cargo.toml" > "$scratch/Cargo.toml"

cd "$scratch"
cargo generate-lockfile --offline >/dev/null 2>&1

status=0
# expect_fail <gate> <reason-regex> <command...>: the gate must exit non-zero and say why.
expect_fail() {
    local gate="$1" reason="$2"; shift 2
    if "$@" >"$scratch/$gate.log" 2>&1; then
        echo "FAIL  $gate accepted the bad crate"
        status=1
    elif ! grep -Eq "$reason" "$scratch/$gate.log"; then
        echo "FAIL  $gate failed for the wrong reason (wanted /$reason/):"
        tail -n 15 "$scratch/$gate.log"
        status=1
    else
        echo "ok    $gate rejects the bad crate"
    fi
}

expect_fail fmt 'Diff in' cargo fmt --all --check
expect_fail taplo 'not properly formatted' taplo fmt --check crates/bad-crate/Cargo.toml
expect_fail clippy 'unwrap_used|used `unwrap\(\)`' cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
# Every lint the ratchet added that the fixture can trip must show up in the same run.
for lint in as-underscore format-push-string fn-params-excessive-bools too-many-arguments create-dir unseparated-literal-suffix; do
    if ! grep -Eq "clippy::$lint" "$scratch/clippy.log"; then
        echo "FAIL  clippy did not report clippy::$lint on the bad crate"
        status=1
    fi
done
expect_fail doc 'unresolved link' env RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items --locked
expect_fail deny 'openssl' cargo deny --locked --offline check bans
expect_fail unused-deps 'unused dependency .openssl' cargo check --workspace --locked
expect_fail machete 'openssl' cargo-machete --with-metadata

exit "$status"
