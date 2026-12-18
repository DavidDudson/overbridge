default: check

# Every CI job is one recipe below, so `just check` runs exactly what CI runs
# (CI additionally runs `test-macos`, a subset of `test`, on macOS). `test` includes lint-config.
check: lint lint-skills typecheck build test rust-build rs-test rs-fmt rs-clippy rs-doc rs-deny rs-machete rs-arch rs-fixture rust-budget

# Config and schema contract tests (overbridge.schema.json, config.schema.json, example, dogfooded overbridge.yml).
config_tests := "test/config-errors.test.ts test/root-config.test.ts test/project-config.test.ts"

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
    bun run dead-exports

lint-skills:
    cargo run --locked -q -p ob -- skills lint plugin plugin-review

lint-config:
    cargo build --locked -p ob-hook
    OVERBRIDGE_HOOK_BIN="$PWD/target/debug/ob-hook" bun test/run.ts {{config_tests}}

typecheck:
    bun run typecheck

# The CLI is run from source; build proves it bundles and starts.
build:
    rm -rf .build-check
    bun build src/cli.ts --target=bun --outdir .build-check
    bun .build-check/cli.js help > /dev/null
    rm -rf .build-check

# The check-queue e2e suite against the Rust `ob` binary: `ob` runs `check` itself and execs the TypeScript CLI for the rest.
rust-e2e-check:
    cargo build --release --locked -p ob
    OVERBRIDGE_E2E_BIN="$PWD/target/release/ob" bun test/run.ts test/e2e-check-queue.test.ts

# Unit tests: every non-e2e file outside config_tests, split in two by alternate files (n = 1 or 2).
test-unit n:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build --release --locked -p ob
    export OVERBRIDGE_E2E_BIN="$PWD/target/release/ob" OVERBRIDGE_TS="$PWD/test/helpers/ts-cli.sh"
    files=$(ls test/*.test.ts | grep -v '/e2e-' | grep -vxF -f <(printf '%s\n' {{config_tests}}) | awk -v n={{n}} 'NR % 2 == n % 2')
    bun test/run.ts $files

test-unit-all: (test-unit "1") (test-unit "2")

# Drives the Rust `ob` binary, which runs `new` itself and execs the TypeScript CLI for the rest.
test-e2e-check:
    cargo build --release --locked -p ob
    OVERBRIDGE_E2E_BIN="$PWD/target/release/ob" bun test/run.ts test/e2e-check-queue.test.ts test/e2e-check-hold.test.ts test/e2e-check-wake.test.ts test/e2e-check-failures.test.ts test/e2e-check-pre-commit.test.ts

# Drives the Rust `ob` binary: it runs the lifecycle commands it ported and execs the TypeScript CLI for the rest.
test-e2e-workspace:
    cargo build --release --locked -p ob
    OVERBRIDGE_E2E_BIN="$PWD/target/release/ob" bun test/run.ts test/e2e-workspace.test.ts test/e2e-relaunch.test.ts test/e2e-shell.test.ts

test-e2e-misc:
    cargo build --release --locked -p ob
    OVERBRIDGE_E2E_BIN="$PWD/target/release/ob" OVERBRIDGE_TS="$PWD/test/helpers/ts-cli.sh" bun test/run.ts test/e2e-apps.test.ts test/e2e-git-hook.test.ts

# The e2e files in the list drive the Rust `ob` binary, which runs `new` itself.
test-macos:
    cargo build --release --locked -p ob
    OVERBRIDGE_E2E_BIN="$PWD/target/release/ob" bun test/run.ts {{macos_tests}}

# Rust workspace (Cargo.toml, crates/*). The toolchain is pinned in rust-toolchain.toml.
# Lint, format and dependency policy: Cargo.toml [workspace.lints], clippy.toml (+ clippy.core.toml for core crates), rustfmt.toml, taplo.toml, deny.toml.
# Each rs-* gate is one CI job behind `ci-ok`; agents run them as `overbridge check overbridge -- just rs-<gate>`.
rust-build:
    cargo build --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --locked

rs-test:
    cargo test --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --locked --profile ci

rs-fmt:
    cargo fmt --all --check
    taplo fmt --check

rs-clippy:
    cargo clippy --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --all-targets --all-features --locked --profile ci -- -D warnings

rs-doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --no-deps --document-private-items --locked --profile ci

# The GUI crate links the system's display, font and GPU libraries, so the gates above leave it out and these two cover it
# (CI installs the libraries; the dev shell carries them). Its crate and proc-macro budget is the [gui] section of arch/budget.toml.
gui-clippy:
    cargo clippy -p ob-gui -p ob-terminal-gpui -p ob-gui-diff-gpui --all-targets --locked --profile ci -- -D warnings

gui-test:
    cargo test -p ob-gui -p ob-terminal-gpui -p ob-gui-diff-gpui --locked --profile ci

rs-deny:
    cargo deny --locked --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui check

gui-deny:
    cargo deny --locked --manifest-path crates/ob-gui/Cargo.toml --config deny.gui.toml check

# Compile-time and dependency budget (arch/budget.toml): clean-check time, unique crates, proc-macro crates. Crate count and proc-macros block; the time cap follows `time-mode`.
# Options: --runs N (median of N clean checks), --skip-time, --enforce (fail on a breach whatever the mode)
rust-budget *args:
    cargo xtask budget {{args}}

# Unused dependencies. `cargo-machete` is not on the cargo subcommand path in every shell, so call the binary.
rs-machete:
    cargo-machete --with-metadata

# Layer map and names, fan-out, module cycles, pub budget, file lines, newtype, constructor, conversion, Deref, &mut self, dyn, trait-size, expect-budget and
# clippy-copy rules clippy cannot express (arch/arch.toml, arch/expect-budget.toml). Also run by rs-test.
rs-arch:
    cargo xtask arch

# Every gate above must fail on xtask/fixtures/bad-crate (a copy run in a scratch workspace; the fixture is not a member).
rs-fixture:
    bash xtask/fixtures/run.sh

# Every Rust gate in one go: the local loop. CI runs each as its own job.
rs-check: rs-fmt rs-clippy rs-doc rs-deny rs-machete rs-arch rs-test rs-fixture gui-clippy gui-test gui-deny

# Time the hook commands over the synthetic corpus, A/B alternating, cold and warm; JSON on stdout.
# Options: --n 500 --a "<cmd>" --b "<cmd>" --only pre-bash,stop --temps cold,warm --wrapper <overbridge> --table
bench-hooks *args:
    bun tools/bench-hooks.ts {{args}}

# `status` wall time, TypeScript against the `ob` binary (`cargo build --release -p ob` first)
bench-status *args:
    bun tools/bench-status.ts {{args}}

# GUI startup, idle CPU and memory of the head build against a base build, run in alternation (tools/gui-bench.ts); needs a display.
# Options: --head <ob-gui> --base <ob-gui of the base> --runs 10 --idle-seconds 60. With --base a regression exits 1.
gui-bench *args:
    bun tools/gui-bench.ts {{args}}

# Whether the GUI matches tmux on every blocking row (docs/gui/parity.json); exits 1 while any is open, so the default stays tmux.
gui-parity:
    bun tools/gui-parity.ts

# Start the browser panel's Chromium over a tiny page and report ready time, processes, PSS and idle CPU (JSON, then the budget table).
# Options: --headless --idle-seconds 10 --table --check
browser-bench *args:
    bun tools/bench-browser.ts {{args}}
# Idle resident memory of the Rust MCP server (build it first with `cargo build --release -p ob-mcp`).
mcp-rss:
    bun tools/mcp-rss.ts "target/release/ob-mcp"

# Release build of the workspace through Nix (crane); prints the store path.
rust-nix:
    nix build .#rust --no-link --print-out-paths

# Run the CLI from source
overbridge *args:
    bun src/cli.ts {{args}}
