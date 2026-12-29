---
paths:
  - "Cargo.toml"
  - "clippy.toml"
  - "clippy.core.toml"
  - "rustfmt.toml"
  - "deny.toml"
  - "taplo.toml"
  - "xtask/fixtures/**"
  - "crates/*/clippy.toml"
  - "flake.nix"
  - "rust-toolchain.toml"
  - "crates/ob-smoke/**"
  - "crates/*/Cargo.toml"
  - "crates/ob/src/**"
  - "xtask/**"
  - "arch/**"
  - ".cargo/config.toml"
  - "docs/rust-style.md"
  - "xtask/tests/guide.rs"
---

- Change a workspace-wide lint level in the root `Cargo.toml` `[workspace.lints]`, never per crate. Members opt in with `[lints] workspace = true`. `unsafe_code` stays forbidden.
- Keep `cargo::unused_dependencies` denied. Build every crane `buildDepsOnly` through `buildDeps` in `flake.nix`, since it compiles stub sources.
- Relax a rule with `#[expect(lint, reason = "...")]` at the narrowest scope. `#[allow]` is denied.
- A core (pure) crate carries a byte-for-byte copy of `clippy.core.toml` as its `clippy.toml`, since a per-crate file replaces the root one. Change the template and every copy together.
- Each duplicate crate version needs a `skip` entry with a reason in `deny.toml` (`multiple-versions` is denied). An `ignored` entry for `rs-machete` needs a comment.
- Name manifests under `xtask/fixtures/bad-crate` `Cargo.toml.fixture` so tools skip them. When you add a gate, add a violation it must reject to the fixture: `rs-fixture` fails unless every gate rejects it for the intended reason.
- `rs-clippy`, `rs-check-nodev`, `rs-clippy-mac` and `rs-doc` are steps of the `rust / lint` CI job; `rs-fmt`, `rs-deny`, `rs-machete`, `rs-arch`, `rs-fixture` and `version-check` are steps of the `rust / static` job. Run the narrow forms: `overbridge check overbridge -- cargo clippy -p <crate> --all-targets -- -D warnings` and `overbridge check overbridge -- cargo test -p <crate> [filter]`. Keep them on the dev profile so they share artifacts.

- Format with `overbridge fmt overbridge` (`commands.format`), never `overbridge shell overbridge -- cargo fmt`, which needs a `cargo` allow rule.
- Keep the app version only in `[workspace.package]` of the root `Cargo.toml`: crates inherit it and `flake.nix` reads it. The plugin JSON files carry none. It stays `0.1.0-dev` on `main`; the release workflow writes the real version (`cargo xtask version-set`) on the tagged commit. `just version-check` must pass.
- Keep the toolchain in `rust-toolchain.toml`; `flake.nix` reads it. Add a Rust crate or dependency without breaking the `rust / nix` job: a PR runs it (x86_64-linux release package) only when it changes `flake.nix`, `flake.lock` or `rust-toolchain.toml`, so a new native dependency or a file outside the flake's source filter first breaks on main; change `flake.nix` in the same PR. Main adds the test check and aarch64-linux, nightly aarch64-darwin, the default package with the window included. PRs lint aarch64-apple-darwin from Linux (`just rs-clippy-mac`, zig as the C compiler), so a C dependency must cross-compile with zig. The dev shell lacks its tools: fix a failed `rs-clippy-mac` step of `rust / lint` from the job log.
- Take `ob`, `obd` and `ob-hook` from the one `bins` derivation in `flake.nix`, whose dependency build names the same packages. A new shipped binary joins both `bins` and the release build in `.github/actions/package`, never its own `-p` derivation. It also joins `releaseBins` and the binary loop of `release.yml`'s `nix` job.
- Keep `nix/prebuilt.json` off `main`: `release.yml` writes it into the tag commit (`.github/scripts/nix-prebuilt.sh`), and `flake.nix` fetches the archives it names only when its version matches the workspace's. Move the `release` branch only after the tag's hashes and build pass.
- Build the Nix `rust-clippy` and `rust-test` checks in the `ci` profile, and release dependencies without tests. A test that needs a host tool or locale gets it in `rust-test` (`nativeCheckInputs`, `preCheck`).
- Leave `just rs-check` and `just rust-nix` to CI. Reproduce a `just rs-check` or `just rs-test` failure with the failing gate's own recipe or `cargo test -p <crate>`; run `just rust-nix` through `overbridge check` only to reproduce its failure.
- Delete `crates/ob-smoke` once real crates cover its dependencies.

- Declare every dependency once in `[workspace.dependencies]` with default features off and the used features named. Crates take it with `dep.workspace = true` and set `[lints] workspace = true`.
- Give a new dependency a one-line reason comment in `[workspace.dependencies]`.
- Do not use `unsafe`, `unwrap`, `expect`, `panic`, `todo`, `dbg` or `print_*` outside tests.
- Keep `Cargo.lock` committed. Keep the toolchain pin only in `rust-toolchain.toml`; the dev shell and CI read it.
- To reproduce a CI job, run its recipe on its own: `overbridge check overbridge -- just <rs-fmt|rs-clippy|rs-doc|rs-deny|rs-machete|rs-test|rs-fixture|rs-check-nodev>`.
- Add a CI gate as a step of an existing job; a new job waits for its own runner.
- Register a new `ob` command as a row in `ob_cli::PORTED` plus a golden case.

- Run `cargo xtask arch` (`just rs-arch`) and `cargo xtask budget` (`just rust-budget`) through `overbridge check`. `cargo test -p xtask` runs the arch rules too.
- Put arch data in `arch/arch.toml` (layer map, `[layer-names]`, `[core]`, `raw-ok`). Keep per-crate numeric ceilings out of it: a rule that needs a number to be bumped in every PR is not an arch rule.
- A new crate needs a layer in `arch/arch.toml`. Set layers by role, not dependency depth; a layer number without a name fails as `layer-unnamed`. A crate may depend only on strictly lower layers.
- Escape one finding with `// arch-allow(<rule>): <reason>` on the line above the item.
- Give every new xtask rule a fixture pair in `xtask/tests/fixtures/{ok,bad}` and a test with the literal expected output (`path:line rule-id message`).
- Keep checks syntactic (`syn`). Do not add dylint or rustdoc-JSON rules unless the rule needs type information.
- Keep `xtask/src/budget/eval.rs` and `parse.rs` pure; `budget/shell.rs` is the only spawn (`Cargo` trait, faked in tests).
- Put compile-time and dependency caps in `arch/budget.toml`. A GUI crate is added to `[gui] crates` in the PR that creates it, so its dependency graph counts against `[gui]` caps, not the server's.
- Keep `time-mode = "report"` until the date and `max-check-seconds` that the comment in `arch/budget.toml` names; switching to `"block"` is its own PR.

- Keep the plain ```rust blocks in `docs/rust-style.md` compiling: `xtask/tests/guide.rs` builds the first as the `ob_units` library and the rest as `ob_view` with `-D warnings`. Show non-compiling examples as ```rust,ignore.
- Keep the first rust block the `ob_units` example; the guide test depends on the block order.
- Keep the lint set in the guide equal to `[workspace.lints]` in `Cargo.toml`.
