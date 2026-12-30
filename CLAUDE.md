# overbridge

Rust CLI. `just check` = docs allowlist lint + skills lint + config and mod specs + the Rust gates. It leaves out the GUI, docs-site, macOS clippy and Nix jobs that CI also runs (`.github/workflows/ci.yml`). The required check is `ci-ok`.

Area rules live in `.agents/rules/*.md` (`.claude/rules` links to it), each scoped by `paths:` globs so it loads only when you touch those paths. When you change an area's contract, update its rule file in the same PR; a rule states what to do, never how things are or were. Don't add area rules here: this file loads on every call of every session and subagent.
- Don't write decision records, ADRs, spike docs, architecture notes or internal porting notes; user-facing upgrade guides live only in `site/content/migrations`. Put a spike's outcome and a decision in the GitHub issue or epic; put a binding rule in `.agents/rules`. `docs/` holds only the files listed in `.github/scripts/docs-allowlist.sh`, which `just lint` enforces.

Rules that apply everywhere:

- `overbridge hook` and `guard --record` run on every tool call, so they load a fixed list of modules. Before adding an import to any file the hook loads, read `.agents/rules/hook.md`.
- Keep code generic: no repo names, ports, URLs, or branch conventions outside config. Config that can loosen safety (`hooks`, `buttons`, `guard`, `timeouts`, `check-scope`, and the other root-only blocks) is read only from the root `config.yml`. A new config key goes in the schema (`config.schema.json` or `overbridge.schema.json`), the example file, and the README.
- Gate every breaking change (`!` or `BREAKING CHANGE:`) behind `ob_proc::next_major`: the old behaviour stays the default, and both paths are tested. A change that removes a gate releases it to stable. A breaking change that cannot be gated (plugin skills, manifests, packaging) needs the user's approval first.
- Process lookups go through `crates/ob-proc`, state changes through `with_state`. Every periodic child, `gh` and `git` call has a time limit.
- Keep logic pure over injected dependencies and unit-test it. Put I/O in a thin `*-run` or `*-cmd` crate. Tests never call a real `gh`, `jira`, or server (`start: false`).
- The guard fails closed. Any new path that removes or lists workspaces skips orchestration tabs and admin, iceboxed, and review workspaces.
- History and stats never store prompt text, Bash text, or secrets.
- A CLI command that agents call needs a row in `proto/native-tools.json` and `proto/mcp-tools.json` (hand-edited; `crates/ob-mcp/tests/replay.rs` and the golden for `native-tools md` catch drift). Then regenerate `plugin/skills/workspace/tools.md` (`overbridge native-tools md`). Keep the plugin skills in step with CLI commands and flags.
- Run Rust tests scoped: `overbridge check overbridge -- cargo test -p <crate> [filter]`. CI runs the full `just rs-test`. `just test` is the config contract. `crates/ob/tests/repo_guards.rs` pins the skills' load-bearing lines and the `.github/scripts` decisions.
- Neither `plugin.json` has a `version`, on purpose: Claude Code then versions each plugin by its git commit. A new review persona needs a row in the panel table in `plugin-review/skills/mob-review/panel.md`.
- After a PR merges to `main`, bump the `ws` input in nix-home (`nix flake update ws`, its own commit and PR).

Rust (`Cargo.toml`, `crates/`, `xtask/`): style rules are in [docs/rust-style.md](docs/rust-style.md) and `.agents/rules/rust-build.md`; through `overbridge check`, run `cargo clippy -p <crate> --all-targets --keep-going -- -D warnings`, `cargo test -p <crate>` and `just rust-budget`, naming every changed crate in one command (`-p a -p b`). Leave `just rs-check` to CI. Dependency and proc-macro caps live in `arch/budget.toml`.
