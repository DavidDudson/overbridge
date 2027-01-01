default: check

# CI jobs call the recipes below. `check` leaves out the GUI, docs-site, macOS clippy and Nix jobs (`rs-check` has the GUI gates, `docs-check` the site).
check: lint lint-skills lint-config version-check test-mods rs-check-nodev rs-test rs-fmt rs-clippy rs-doc rs-deny rs-machete rs-arch rs-fixture rust-budget

harness-poll-check:
    bash .github/scripts/harness-poll.sh run

# The config contract and the mod specs. The Rust suite is `rs-test`.
test: lint-config test-mods

lint:
    bash .github/scripts/docs-allowlist.sh
    bash .github/scripts/prompt-lint.sh
    bash .github/scripts/demo.sh check

# The lint target of `check --changed`: a subset of CI's static gates.
static: lint rs-fmt rs-doc rs-machete rs-arch

# The docs site (site/, Zola). `docs` builds to site/public; `docs-serve` serves with reload; `docs-check` is the CI gate (build plus internal links).
docs-gen:
    bash site/scripts/gen-reference.sh

docs-meta: docs-gen demo-fetch
    mkdir -p site/data
    printf 'version = "%s"\n' "$( (git tag --list 'v[0-9]*' --sort=-v:refname 2>/dev/null; grep -m1 '^version = ' Cargo.toml | cut -d'"' -f2) | sed '/-nightly/d; s/^v//' | sed -n 1p)" > site/data/version.toml

docs: docs-meta
    zola --root site build

docs-serve: docs-meta
    zola --root site serve

docs-check: docs-meta
    bash site/scripts/contrast.sh
    zola --root site check --skip-external-links
    zola --root site build

# External links, as errors. Nightly only: another site going down must not fail a pull request.
docs-links: docs-meta
    sed 's/^external_level = .*/external_level = "error"/' site/config.toml > site/links.toml
    zola --root site --config links.toml check

lint-skills:
    cargo run --locked -q -p ob -- skills lint plugin plugin-review

# Config contract: generated schema, example and reference match the section structs, the corpus replays, the manual (docs/manual.md) names every schema key.
lint-config:
    cargo test --locked -p ob --test config_sections --test config_readme
    cargo test --locked -p ob-config

# The bundled mods are plain JavaScript; their specs run on node's own runner.
test-mods:
    node --test 'mods/*/test/*.test.mjs'

# Rust workspace (Cargo.toml, crates/*). The toolchain is pinned in rust-toolchain.toml.
# Lint, format and dependency policy: Cargo.toml [workspace.lints], clippy.toml (+ clippy.core.toml for core crates), rustfmt.toml, taplo.toml, deny.toml.
# CI runs the rs-* gates as jobs or job steps behind `ci-ok`; agents run them as `overbridge check overbridge -- just rs-<gate>`.
# Libs and bins without dev-dependencies, so a feature only a dev-dependency turns on cannot hide a compile error.
rs-check-nodev:
    cargo check --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --exclude ob-gui-screensaver-gpui --exclude ob-gui-drive --exclude ob-provider-languages-highlight --exclude ob-provider-typescript-highlight --locked --profile ci

# cargo-nextest runs one process per test and kills a hung one (.config/nextest.toml). It skips doctests; add `cargo test --doc` if a crate gains one.
rs-test *args:
    cargo nextest run --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --exclude ob-gui-screensaver-gpui --exclude ob-gui-drive --exclude ob-provider-languages-highlight --exclude ob-provider-typescript-highlight --locked --cargo-profile ci {{args}}

rs-fmt:
    cargo fmt --all --check
    taplo fmt --check

# Point git at .githooks: its pre-commit formats the staged Rust and TOML files.
hooks:
    git config core.hooksPath .githooks

# The writing form of rs-fmt.
rs-fmt-fix:
    cargo fmt --all
    taplo fmt

rs-clippy:
    cargo clippy --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --exclude ob-gui-screensaver-gpui --exclude ob-gui-drive --exclude ob-provider-languages-highlight --exclude ob-provider-typescript-highlight --all-targets --all-features --locked --profile ci -- -D warnings

# rs-clippy for macOS, from any host: zig compiles the C dependencies. Needs the aarch64-apple-darwin target, zig and cargo-zigbuild.
rs-clippy-mac:
    cargo-zigbuild clippy --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --exclude ob-gui-screensaver-gpui --exclude ob-gui-drive --exclude ob-provider-languages-highlight --exclude ob-provider-typescript-highlight --all-targets --all-features --locked --profile ci --target aarch64-apple-darwin -- -D warnings

rs-doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --exclude ob-gui-screensaver-gpui --exclude ob-gui-drive --exclude ob-provider-languages-highlight --exclude ob-provider-typescript-highlight --no-deps --document-private-items --locked --profile ci

# The GUI crate links the system's display, font and GPU libraries, so the gates above leave it out and these two cover it
# (CI installs the libraries; the dev shell carries them). Its crate and proc-macro budget is the [gui] section of arch/budget.toml.
gui-clippy:
    cargo clippy -p ob-gui -p ob-terminal-gpui -p ob-gui-diff-gpui -p ob-gui-screensaver-gpui -p ob-gui-drive -p ob-provider-languages-highlight -p ob-provider-typescript-highlight --all-targets --locked --profile ci -- -D warnings

# The window against a real obd on a throwaway root: it must draw and list the seeded workspaces. Needs a display.
gui-smoke:
    cargo build -p obd -p ob-gui --locked --profile ci
    .github/scripts/gui-smoke.sh target/ci/obd target/ci/ob-gui

# Develop the window against the stub daemon (no obd, repo or agent; `just gui-scenarios` lists the scenarios). Rebuilds and relaunches
# on every change under crates/ or proto/fixtures/gui, and re-reads target/gui-dev/theme.json on save: edit its token colours
# (`{"background": "#101010"}`) and the open window redraws. Needs cargo-watch (the dev shell has it).
gui-dev scenario="full":
    mkdir -p target/gui-dev
    test -e target/gui-dev/theme.json || echo '{}' > target/gui-dev/theme.json
    OB_GUI_STUB={{scenario}} OB_GUI_THEME="$PWD/target/gui-dev/theme.json" OB_GUI_THEME_WATCH=1 cargo watch -q -c -w crates -w proto/fixtures/gui -i '*.md' -x 'run -p ob-gui'

# One run of the window against the stub daemon, with no rebuild loop.
gui-run scenario="full":
    OB_GUI_STUB={{scenario}} cargo run -p ob-gui

# The window against the real obd on a throwaway root: seeded workspaces and agents, a gh shim that refuses writes, no
# network, nothing of yours touched. Slower to start than the stub; use it to see the real daemon's shapes and change stream.
gui-dev-live:
    cargo build -p obd -p ob-gui
    .github/scripts/gui-live.sh target/debug/obd target/debug/ob-gui

# The stub scenarios `gui-dev` and `gui-run` take; the palette (ctrl-k, "Scenario: ") switches them in the open window.
gui-scenarios:
    @echo "full empty many long unicode waiting login-expired ci-failing action-fails errors old-server offline groups requests vacant restoring headers orchestrator finished armada-running armada-blocked armada-finished loop-running audit changelog bench armada-fleet key-changes signatures plan-approval matters screensaver"

# A PNG of the window on a stub scenario, rendered headless (cage, grim and lavapipe: no display, no GPU), at a window size.
# `just gui-shot many 1920x1080` writes target/gui-shots/many-1920x1080.png. The dev shell has the tools; OB_GUI_ICD names
# the lavapipe ICD when /run/opengl-driver has none. `GUI_SHOT_STEPS=<file>` plays pointer and keyboard steps first.
gui-shot scenario="full" size="1280x720":
    cargo build -p ob-gui -p ob-gui-drive -p ob-provider-languages-highlight -p ob-provider-typescript-highlight
    .github/scripts/gui-shot.sh {{scenario}} target/gui-shots/{{scenario}}-{{size}}.png {{size}}

# Every checked-in flow played headless with nothing recorded, four at a time: a step whose expected state is not drawn fails. CI runs this.
gui-flows profile="dev":
    cargo build -p ob-gui -p ob-gui-drive -p ob-provider-languages-highlight -p ob-provider-typescript-highlight --locked --profile {{profile}}
    printf '%s\n' test/gui-flows/*.flow | GUI_RECORD_BIN=target/{{ if profile == "dev" { "debug" } else { profile } }}/ob-gui xargs -P 4 -n 1 .github/scripts/gui-record.sh --check

# A flow file (test/gui-flows) played headless and recorded: target/gui-flows/<name>.mp4, .gif and .png.
gui-record flow:
    cargo build -p ob-gui -p ob-gui-drive -p ob-provider-languages-highlight -p ob-provider-typescript-highlight
    .github/scripts/gui-record.sh test/gui-flows/{{flow}}.flow

# A feature demo: demos/<name>.sh played headless against stub data (.github/scripts/demo.sh). Run in the dev shell.
demo-gui name:
    cargo build -p ob-gui -p ob-gui-drive -p ob-provider-languages-highlight -p ob-provider-typescript-highlight
    .github/scripts/demo.sh record gui {{name}}

demo-tui name:
    cargo build -p ob -p ob-hook -p obd
    .github/scripts/demo.sh record tui {{name}}

# Uploads the recorded media to the `demos` release; the manifest in site/demos/ is what you commit.
demo-publish name:
    .github/scripts/demo.sh publish {{name}}

demo-fetch:
    bash .github/scripts/demo.sh fetch

# For a GitHub release or a README, which cannot play the site's video.
demo-gif name:
    .github/scripts/demo.sh gif {{name}}

# A PNG of each scenario at the default size, for a look at all of them at once.
gui-shots:
    cargo build -p ob-gui
    for scenario in full empty many long unicode waiting login-expired ci-failing action-fails errors old-server offline groups requests vacant restoring headers orchestrator finished armada-running armada-blocked armada-finished loop-running audit changelog checks perf work running demo bench armada-fleet key-changes signatures plan-approval matters screensaver held-review handed sdk-view; do .github/scripts/gui-shot.sh "$scenario" "target/gui-shots/$scenario-1280x720.png" || exit 1; done

# Startup, idle renders and CPU, and memory per round of workspace visits, headless (see .github/scripts/gui-bench.sh).
gui-bench scenario="bench" idle_seconds="10" rounds="3":
    cargo build --release -p ob-gui
    cargo build --release -p ob-pty --example session_host
    .github/scripts/gui-bench.sh target/release/ob-gui {{scenario}} {{idle_seconds}} {{rounds}}

# The goldens: six scenarios rendered headless and compared byte for byte with test/gui-golden/. Lavapipe is deterministic on one
# machine; a Mesa upgrade can move pixels, so this runs locally and not in CI. `just gui-golden-bless` rewrites them.
gui-golden:
    cargo build -p ob-gui
    for scenario in full empty many waiting armada-running screensaver; do .github/scripts/gui-shot.sh "$scenario" "target/gui-shots/golden-$scenario.png" || exit 1; cmp "target/gui-shots/golden-$scenario.png" "test/gui-golden/$scenario.png" || { echo "gui-golden: $scenario differs from test/gui-golden/$scenario.png (just gui-golden-bless accepts it)"; exit 1; }; done

# Scripted pointer and keyboard input against the real window: a click, drag, scroll, text or key step must redraw it.
gui-input:
    cargo build -p ob-gui -p ob-gui-drive -p ob-provider-languages-highlight -p ob-provider-typescript-highlight
    GUI_SHOT_STEPS=test/gui-input/smoke.steps .github/scripts/gui-shot.sh full target/gui-shots/input.png

gui-golden-bless:
    cargo build -p ob-gui
    mkdir -p test/gui-golden
    for scenario in full empty many waiting armada-running screensaver; do .github/scripts/gui-shot.sh "$scenario" "test/gui-golden/$scenario.png" || exit 1; done

gui-test:
    cargo test -p ob-gui -p ob-terminal-gpui -p ob-gui-diff-gpui -p ob-gui-screensaver-gpui -p ob-gui-drive -p ob-provider-languages-highlight -p ob-provider-typescript-highlight --locked --profile ci

rs-deny:
    cargo deny --locked --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --exclude ob-gui-screensaver-gpui --exclude ob-gui-drive --exclude ob-provider-languages-highlight --exclude ob-provider-typescript-highlight check

gui-deny:
    cargo deny --locked --manifest-path crates/ob-gui/Cargo.toml --config deny.gui.toml check
    cargo deny --locked --manifest-path crates/ob-gui-drive/Cargo.toml --config deny.gui.toml check

# Per-crate build timings: run `cargo clean` first for a cold report (a warm target dir shows near-zero times). Writes target/cargo-timings/cargo-timing.html (open it to see the critical path).
# Speed knobs live in Cargo.toml: [profile.dev], [profile.dev.package."*"], [profile.ci] and [profile.release].
# flake.nix builds the packages in `release` and the `rust-clippy` and `rust-test` checks in `ci`.
build-timings:
    cargo build --workspace --exclude ob-gui --exclude ob-terminal-gpui --exclude ob-gui-diff-gpui --exclude ob-gui-screensaver-gpui --exclude ob-gui-drive --exclude ob-provider-languages-highlight --exclude ob-provider-typescript-highlight --locked --timings

# Compile-time and dependency budget (arch/budget.toml): clean-check time, unique crates, proc-macro crates. Crate count and proc-macros block; the time cap follows `time-mode`.
# Options: --runs N (median of N clean checks), --skip-time, --enforce (fail on a breach whatever the mode)
rust-budget *args:
    cargo xtask budget {{args}}

# Unused dependencies. `cargo-machete` is not on the cargo subcommand path in every shell, so call the binary.
rs-machete:
    cargo-machete --with-metadata

# Layer map and names, newtype, constructor, conversion, Deref, &mut self, dyn and clippy-copy rules
# clippy cannot express (arch/arch.toml). Also run by rs-test.
rs-arch:
    cargo xtask arch

# Every gate above must fail on xtask/fixtures/bad-crate (a copy run in a scratch workspace; the fixture is not a member).
rs-fixture:
    bash xtask/fixtures/run.sh

# Every Rust gate in one go: the local loop. CI runs them as jobs or job steps.
rs-check: rs-fmt rs-clippy rs-doc rs-deny rs-machete rs-arch rs-test rs-fixture gui-clippy gui-test gui-deny

# One version: every declared version equals `[workspace.package]` in Cargo.toml. Pass built binaries (a Nix result's `bin/ob`) to check what they report.
version-check *bins:
    cargo xtask version-check {{bins}}

# Release build of the workspace through Nix (crane); prints the store path.
rust-nix:
    nix build .#rust --no-link --print-out-paths

# Run the CLI from source
overbridge *args:
    cargo run --locked -q -p ob -- {{args}}
