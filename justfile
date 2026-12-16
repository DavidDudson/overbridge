default: check

# Every CI job is one recipe below, so `just check` runs exactly what CI runs
# (CI additionally runs `test-macos`, a subset of `test`, on macOS). `test` includes lint-config.
check: lint lint-skills typecheck build test rust-build rs-test rs-fmt rs-clippy rs-doc rs-deny rs-machete rs-arch rs-fixture rust-budget

# Config and schema contract tests (overbridge.schema.json, config.schema.json, example, dogfooded overbridge.yml).
config_tests := "test/config-corpus.test.ts test/config-errors.test.ts test/root-config.test.ts test/project-config.test.ts"

# Files that exercise platform-specific code (ps/taskpolicy/nice, process groups, paths).
macos_tests := "test/proc.test.ts test/proc-tree.test.ts test/proc-usage.test.ts test/cpu-priority.test.ts test/check-priority.test.ts test/pressure.test.ts test/bounded.test.ts test/paths.test.ts test/util.test.ts test/usage-series.test.ts test/apps.test.ts test/isolation.test.ts test/repo-unlock.test.ts test/e2e-check-queue.test.ts test/e2e-check-hold.test.ts test/e2e-check-wake.test.ts"

# No args: the whole suite (every CI test job). With args: those files only.
[positional-arguments]
test *args:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ "$#" -gt 0 ]; then exec bun test/run.ts "$@"; fi
    just lint-config test-unit-all test-e2e-check test-e2e-workspace test-e2e-misc

lint:
    bun run lint

lint-skills:
    bun src/cli.ts skills lint plugin plugin-review

lint-config:
    bun test/run.ts {{config_tests}}

typecheck:
    bun run typecheck

# The CLI is run from source; build proves it bundles and starts.
build:
    rm -rf .build-check
    bun build src/cli.ts --target=bun --outdir .build-check
    bun .build-check/cli.js help > /dev/null
    rm -rf .build-check

# The check-queue e2e suite against the Rust `ob` binary: `ob` runs `check` itself (OVERBRIDGE_RUST_CLI=on) and execs the TypeScript CLI for the rest.
rust-e2e-check:
    cargo build --release --locked -p ob
    OVERBRIDGE_E2E_BIN="$PWD/target/release/ob" bun test/run.ts test/e2e-check-queue.test.ts

# Unit tests: every non-e2e file outside config_tests, split in two by alternate files (n = 1 or 2).
test-unit n:
    #!/usr/bin/env bash
    set -euo pipefail
    files=$(ls test/*.test.ts | grep -v '/e2e-' | grep -vxF -f <(printf '%s\n' {{config_tests}}) | awk -v n={{n}} 'NR % 2 == n % 2')
    bun test/run.ts $files

test-unit-all: (test-unit "1") (test-unit "2")

test-e2e-check:
    bun test/run.ts test/e2e-check-queue.test.ts test/e2e-check-hold.test.ts test/e2e-check-wake.test.ts test/e2e-check-failures.test.ts test/e2e-check-pre-commit.test.ts

test-e2e-workspace:
    bun test/run.ts test/e2e-workspace.test.ts test/e2e-relaunch.test.ts

test-e2e-misc:
    bun test/run.ts test/e2e-apps.test.ts test/e2e-git-hook.test.ts test/e2e-shell.test.ts

test-macos:
    bun test/run.ts {{macos_tests}}

# Rust workspace (Cargo.toml, crates/*). The toolchain is pinned in rust-toolchain.toml.
# Lint, format and dependency policy: Cargo.toml [workspace.lints], clippy.toml (+ clippy.core.toml for core crates), rustfmt.toml, taplo.toml, deny.toml.
# Each rs-* gate is one CI job behind `ci-ok`; agents run them as `overbridge check overbridge -- just rs-<gate>`.
rust-build:
    cargo build --workspace --locked

rs-test:
    cargo test --workspace --locked --profile ci

rs-fmt:
    cargo fmt --all --check
    taplo fmt --check

rs-clippy:
    cargo clippy --workspace --all-targets --all-features --locked --profile ci -- -D warnings

rs-doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items --locked --profile ci

rs-deny:
    cargo deny --locked check

# Compile-time and dependency budget (arch/budget.toml): clean-check time, unique crates, proc-macro crates. Report-only until its mode says block.
# Options: --runs N (median of N clean checks), --skip-time, --enforce (fail on a breach whatever the mode)
rust-budget *args:
    cargo xtask budget {{args}}

# Unused dependencies. `cargo-machete` is not on the cargo subcommand path in every shell, so call the binary.
rs-machete:
    cargo-machete --with-metadata

# Layer map, newtype, constructor, conversion, Deref, &mut self, dyn, trait-size, expect-budget and
# clippy-copy rules clippy cannot express (arch/arch.toml, arch/expect-budget.toml). Also run by rs-test.
rs-arch:
    cargo xtask arch

# Every gate above must fail on xtask/fixtures/bad-crate (a copy run in a scratch workspace; the fixture is not a member).
rs-fixture:
    bash xtask/fixtures/run.sh

# Old names, kept while sibling branches still use them; drop once they have merged.
alias rust-test := rs-test
alias rust-fmt := rs-fmt
alias rust-lint := rs-clippy
alias rust-deny := rs-deny

# Differential run of crates/ob-shellview against the TypeScript shell-view and bash-pattern: zero mismatches expected (not in CI; the committed corpus is).
rust-shellview-diff count="1000000" seed="1":
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build --release --locked -p ob-shellview --example diff
    bun tools/shellview-corpus.ts --seed {{seed}} --count {{count}} | target/release/examples/diff

# Re-record the committed corpus from the TypeScript implementation (after a deliberate change to shell-view.ts or bash-pattern.ts, with the Rust port in step).
rust-shellview-corpus:
    bun tools/shellview-corpus.ts --cases proto/fixtures/shellview/pinned.jsonl --seed 1 --count 1200 > proto/fixtures/shellview/corpus.jsonl

# Re-record crates/ob-turn's corpus from the TypeScript turn, usage and context code (after a deliberate change to it, with the Rust port in step).
rust-turn-corpus:
    bun tools/turn-corpus.ts

# Re-record crates/ob-hook's nudge corpus from the TypeScript read, chain, comment, zero-comments and missing-path code (after a deliberate change to it, with the Rust port in step).
rust-nudge-corpus:
    bun tools/nudge-corpus.ts

# Every Rust gate in one go: the local loop. CI runs each as its own job.
rs-check: rs-fmt rs-clippy rs-doc rs-deny rs-machete rs-arch rs-test rs-fixture
alias rust-check := rs-check

# Time the hook commands over the synthetic corpus, A/B alternating, cold and warm; JSON on stdout.
# Options: --n 500 --a "<cmd>" --b "<cmd>" --only pre-bash,stop --temps cold,warm --wrapper <overbridge> --table
bench-hooks *args:
    bun tools/bench-hooks.ts {{args}}

# `status` wall time, TypeScript against the `ob` binary (`cargo build --release -p ob` first)
bench-status *args:
    bun tools/bench-status.ts {{args}}

# TypeScript computeViews against `ob-history perf` over seeded history (needs `cargo build --release -p ob-history`).
bench-perf *args:
    TZ=UTC bun tools/bench-perf-views.ts {{args}}

# `overbridge history` per view: TypeScript against `ob-history` (needs `cargo build --release -p ob-history`)
bench-history *args:
    TZ=UTC bun tools/bench-history-views.ts {{args}}

# `overbridge history` as `ob history` and through `ob mcp`, against the TypeScript CLI (needs `cargo build --release -p ob`).
bench-history-front *args:
    TZ=UTC bun tools/bench-history-front.ts {{args}}

# Re-record proto/fixtures from the TypeScript implementation and regenerate proto/schemas from ob-proto; review the diff.
proto-record:
    bun tools/record-fixtures.ts
    bun tools/gui-fixtures.ts
    OB_PROTO_BLESS=1 cargo test -p ob-proto --test proto

# Idle resident memory of the MCP servers: the TypeScript one and the Rust one (build it first with `cargo build --release -p ob-mcp`).
mcp-rss:
    bun tools/mcp-rss.ts "bun src/cli.ts mcp" "target/release/ob-mcp"

# Release build of the workspace through Nix (crane); prints the store path.
rust-nix:
    nix build .#rust --no-link --print-out-paths

# Run the CLI from source
overbridge *args:
    bun src/cli.ts {{args}}
