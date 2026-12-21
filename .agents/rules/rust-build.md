---
paths:
  - "Cargo.toml"
  - "clippy.toml"
  - "clippy.core.toml"
  - "rustfmt.toml"
  - "deny.toml"
  - "taplo.toml"
  - "arch/expect-budget.toml"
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
- Relax a rule with `#[expect(lint, reason = "...")]` at the narrowest scope. `#[allow]` is denied. Each expect counts against `arch/expect-budget.toml`.
- A core (pure) crate carries a byte-for-byte copy of `clippy.core.toml` as its `clippy.toml`, since a per-crate file replaces the root one. Change the template and every copy together.
- Each duplicate crate version needs a `skip` entry with a reason in `deny.toml` (`multiple-versions` is denied). An `ignored` entry for `rs-machete` needs a comment.
- Name manifests under `xtask/fixtures/bad-crate` `Cargo.toml.fixture` so tools skip them. When you add a gate, add a violation it must reject to the fixture: `rs-fixture` fails unless every gate rejects it for the intended reason.
- `rs-fmt`, `rs-clippy`, `rs-doc`, `rs-deny`, `rs-machete` and `rs-fixture` each run as one CI job behind `ci-ok`. Run the narrow form: `overbridge check overbridge -- cargo clippy -p <crate> --all-targets -- -D warnings`.

- Keep the app version only in `[workspace.package]` of the root `Cargo.toml`: crates inherit it, `flake.nix` reads it, the plugin JSON files carry none, and the release job writes it (`cargo xtask version-set`). `just version-check` must pass.
- Keep the toolchain in `rust-toolchain.toml`; `flake.nix` reads it. Add a Rust crate or dependency without breaking the `rust / nix` job (`rust-{fmt,clippy,test}` checks and the release package on every system).
- Run `just rs-check` for the Rust gates and `just rust-nix` for the Nix build, through `overbridge check`.
- Delete `crates/ob-smoke` once real crates cover its dependencies.

- Declare every dependency once in `[workspace.dependencies]` with default features off and the used features named. Crates take it with `dep.workspace = true` and set `[lints] workspace = true`.
- Give a new dependency a one-line reason comment in `[workspace.dependencies]`.
- Do not use `unsafe`, `unwrap`, `expect`, `panic`, `todo`, `dbg` or `print_*` outside tests.
- Keep `Cargo.lock` committed. Keep the toolchain pin only in `rust-toolchain.toml`; the dev shell and CI read it.
- Run each recipe on its own: `overbridge check overbridge -- just <rs-fmt|rs-clippy|rs-doc|rs-deny|rs-machete|rs-test|rs-fixture|rust-build>`.
- Register a new `ob` command as a row in `ob_cli::PORTED` plus a golden case.

- Run `cargo xtask arch` (`just rs-arch`) and `cargo xtask budget` (`just rust-budget`) through `overbridge check`. `cargo test -p xtask` runs the arch rules too.
- Put arch data in `arch/arch.toml` (layer map, `[layer-names]`, `[core]`, `raw-ok`, `[trait-size]`, `[fan-out]`, `[file-lines]`, `[panic-allow]`, `[stringly-error]`, `[anyhow-in-lib]`, `[assert-in-src]`) and `arch/expect-budget.toml` (per-crate count of `#[expect]` and `// arch-allow(rule): reason` escapes).
- A new crate needs a layer in `arch/arch.toml`. Set layers by role, not dependency depth; a layer number without a name fails as `layer-unnamed`. A crate may depend only on strictly lower layers.
- Ceilings only go down. A number above the real count fails as `<rule>-stale`, so lower the ceiling in the same change that removes the sites. Raising a ceiling or an allow-list entry is a reviewed diff.
- Escape one finding with `// arch-allow(<rule>): <reason>` on the line above the item. Do not raise `expect-budget` to fit a new `#[expect]`.
- Give every new xtask rule a fixture pair in `xtask/tests/fixtures/{ok,bad}` and a test with the literal expected output (`path:line rule-id message`).
- Keep checks syntactic (`syn`). Do not add dylint or rustdoc-JSON rules unless the rule needs type information.
- Keep `xtask/src/budget/eval.rs` and `parse.rs` pure; `budget/shell.rs` is the only spawn (`Cargo` trait, faked in tests).
- Put compile-time and dependency caps in `arch/budget.toml`. A GUI crate is added to `[gui] crates` in the PR that creates it, so its dependency graph counts against `[gui]` caps, not the server's.
- Keep `time-mode = "report"` until the date and `max-check-seconds` that the comment in `arch/budget.toml` names; switching to `"block"` is its own PR.

- Keep the plain ```rust blocks in `docs/rust-style.md` compiling: `xtask/tests/guide.rs` builds the first as the `ob_units` library and the rest as `ob_view` with `-D warnings`. Show non-compiling examples as ```rust,ignore.
- Keep the first rust block the `ob_units` example; the guide test depends on the block order.
- Keep the lint set in the guide equal to `[workspace.lints]` in `Cargo.toml`.
