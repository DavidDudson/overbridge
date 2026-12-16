# overbridge

Bun + TypeScript CLI, no runtime deps. `just check` = lint (oxlint + knip dead exports: delete a dead export or file rather than adding it to the `ignoreIssues` baseline in `knip.json`) + skills lint + typecheck + build smoke + tests (CI runs each as its own job from `.github/workflows/ci.yml`, one `just` recipe each; required check is `ci-ok`; macOS runs only `just test-macos`, so a test that covers platform-specific code goes in its `macos_tests` list).

Module notes live in [docs/architecture.md](docs/architecture.md). Search it for the file or concept you're about to touch (`rg -n 'src/<file>' docs/architecture.md`) and read that entry before you change it. When you add a module or change one's contract, update its entry in the same PR. Don't add module notes here: this file loads on every call of every session and subagent.

Rules that apply everywhere:

- `overbridge hook` and `guard --record` run on every tool call, so they load a fixed list of modules. Before adding an import to any file the hook loads, read the hook entry in docs/architecture.md.
- Keep code generic: no repo names, ports, URLs, or branch conventions outside config. Config that can loosen safety (`hooks`, `buttons`, `guard`, `timeouts`, `check-scope`, and the other root-only blocks) is read only from the root `config.yml`. A new config key goes in the schema (`config.schema.json` or `overbridge.schema.json`), the example file, and the README.
- Process lookups go through `src/proc.ts`, tmux through `src/mux.ts`, state changes through `withState()`. Every periodic child, `gh` and `git` call has a time limit (`bounded`/`watchdog`); `test/bounded-spawns.test.ts` enforces it.
- Keep logic pure over injected dependencies and unit-test it. Put I/O in a thin `*-run.ts` or `*-cmd.ts`. Tests never call a real `gh`, `jira`, tmux, or server (`start: false`).
- The guard fails closed. Any new path that removes or lists workspaces skips orchestration tabs and admin, iceboxed, and review workspaces.
- History and stats never store prompt text, Bash text, or secrets.
- A CLI command that agents call needs a row in `proto/native-tools.json` and `proto/mcp-tools.json` (hand-edited, `crates/ob-mcp/tests/replay.rs` and the golden for `native-tools md` catch drift); then regenerate `plugin/skills/workspace/tools.md` (`overbridge native-tools md`). Keep the plugin skills in step with CLI commands and flags.
- Run tests through `just test [files]` (`test/run.ts`); a plain `bun test` is refused. Keep each `test/e2e-*.test.ts` file under about 400 lines. The files that `src/scaffold.ts` and `src/layout.ts` generate stay idempotent.
- Neither `plugin.json` has a `version`, on purpose: Claude Code then versions each plugin by its git commit. A new review persona needs a row in the panel table in `plugin-review/skills/mob-review/panel.md`.
- After a PR merges to `main`, bump the `ws` input in nix-home (`nix flake update ws`, its own commit and PR).

Rust (`Cargo.toml`, `crates/`, `xtask/`): style rules are in [docs/rust-style.md](docs/rust-style.md) and its entry in docs/architecture.md; run `just rust-check` and `just rust-budget` through `overbridge check`. Dependency and proc-macro caps live in `arch/budget.toml`.
