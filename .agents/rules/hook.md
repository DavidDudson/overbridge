---
paths:
  - "src/cli.ts"
  - "src/git-hook.ts"
  - "src/pre-commit.ts"
  - "test/pre-commit.test.ts"
  - "src/hook-timing.ts"
  - "src/hook-stats.ts"
  - "src/perf-hooks.ts"
  - "crates/ob-hook/src/timing.rs"
  - "crates/ob-hook/**"
  - "crates/ob-guard/**"
  - "crates/ob-shellview/**"
  - "proto/fixtures/guard/**"
  - "proto/fixtures/hook/**"
  - "proto/fixtures/orchestrator/**"
  - "crates/obd-client/**"
  - "crates/ob-hook/src/agent_gate.rs"
  - "crates/ob-hook/tests/agent_gate.rs"
  - "crates/ob-hook/src/cpu.rs"
  - "crates/ob-guard/src/suggest.rs"
  - "src/check-queue.ts"
  - "crates/ob-hook/src/stop.rs"
  - "src/finish.ts"
  - "crates/ob-hook/src/missing_path.rs"
  - "tools/bench-hooks*.ts"
  - "test/bench-hooks.test.ts"
  - "docs/bench/**"
  - "tools/bench-status.ts"
  - "tools/mcp-rss.ts"
---

- Keep `src/cli.ts` free of static imports; load `main.ts` and `git-hook.ts` with dynamic `import()` so a git hook starts fast.
- Dispatch `git-hook` before `main.ts` loads. Import only `paths.ts`, `pre-commit.ts`, `util.ts` and node builtins at the top of `git-hook.ts`; load `config-read.ts` lazily and only for `pre-commit` and `pre-push`.
- Make a hook script run the repo's own hook when overbridge is gone, and give each script its own folder so a hook under another root never loops.
- Add a newly recognised hook to `detectRun` in `src/pre-commit.ts` with a case in `test/pre-commit.test.ts`.

- Keep hook latency records in `<meta>/hook-timing/<ws>.jsonl`, never in the Claude history, so volume does not shorten it.
- Add a new hook stage with `timer.run("<name>", ...)`. Never nest stages: `dominantStage` sums them.
- Import into `hook-timing.ts` only `history.ts`, `paths.ts` and node builtins; the hook and guard load it.
- Set every hook's timeout in `agentStateHooks` (`src/scaffold.ts`).

- Exit 2 means block. Fail closed on internal errors, including an unreadable config.
- Read the guard config only from the root `config.yml`; never from a repo file, so a branch cannot loosen the guard.
- Keep `ob-guard` rule changes and their fixtures in one PR: a rule or reason change edits its case in `proto/fixtures/guard` by hand. `crates/ob-guard/tests/fixtures.rs` replays every case.
- Pin agy rules with `proto/fixtures/guard/agy-*.json`. `guard --agy` prints nothing to allow a call, because agy reads `{}` as a deny.
- The hook imports `server-net.ts` lazily, only where it calls the server. Keep it out of static imports (node:http and node:crypto load cost).
- `crates/ob-hook/src/agy.rs` imports only `json.ts`. Do not add imports to files the hook loads without reading the hook's load list.
- A rule that must see quoted scripts (`bash -c '...'`) reads `shellView`, never `pathView`.
- `backtickedData` refuses a message flag whose double-quoted value holds a backtick pair. Steer to `--body-file`, `-F` or single quotes.
- Refuse `git rebase` and rebasing `git pull` against a shared checkout (any path under the root outside the workspace and its scratch folder). `read-paths` never relaxes this. `crates/ob-guard/tests/no_shared_rebase.rs` fails when overbridge's own sources add a `git rebase` other than `sync-main --rebase`.
- Keep the guard's Bash rules in `BASH_RULES` and advice in `native.rs` over `proto/native-tools.json`. A dropped advice must still yield when a later rule blocks.
- Keep `guard apply|reject` and `admin` user-only in `BASH_RULES`.
- Each workspace's scratch folder (`wsTmpPath`) is readable and writable by that workspace only. `removeWorkspace` deletes it.
- Any new path that removes or lists workspaces must skip admin workspaces (`isAdmin`).

- Keep `ob-hook` free of a tokio runtime. It links `obd` for `obd::files` only; never start a runtime in it, because it runs on every tool call.
- Exit 0 from the recording hook on every failure, unknown event and non-object payload. Only the guard path exits 2.
- `obd-client` is blocking and std-only. Every failure returns `None`/`false` so the caller takes its own path. Never panic or block past `timeout + 200 ms`.
- Throttle server starts to one per 30 s across clients, by the mtime of `<meta>/server.start`. The throttle is spent even when the spawn fails.
- Keep the recording order in `run.rs` and the file formats and key order in `state.rs`, `history.rs`, `edits.rs`, `classify.rs`: `src/agent-state.ts` and other readers parse them.
- Replace a nudge rule's text and its case in `proto/fixtures/nudge/corpus.json` together; `src/corpus_tests.rs` replays every case. The corpus is edited by hand.
- A new hook event or output file needs a case in `proto/fixtures/hook`; `tests/fixtures.rs` replays it byte for byte (times and ids masked).
- A new nudge gets its own `OVERBRIDGE_NO_*` switch through `Env::is_off(Nudge)`.
- Every hook-side network call has a time limit (`POST /gh/invalidate` 800 ms). The guard answers after 20 s (`GUARD_DEADLINE_MS`): a read-only tool proceeds with a note, anything else is blocked.
- A guard payload that is not a JSON object blocks. `--agy` answers in agy's shape (deny as JSON on stdout, exit 0); keep `proto/fixtures/agy` in step.
- Blocks that end `Stop` (`take_compact_restart`, `asked_in_text`) apply only when `stop_hook_active` is false. `asked_in_text` also needs `OVERBRIDGE_NAME`; keep its regexes in step with `src/ask-rule.ts`.
- Secrets in typed text are blanked by `redact_output` before `<meta>/human-input` is written (0600). Never store prompt text anywhere else.
- Run `test/root-config.test.ts`'s `guard hook` block with `OVERBRIDGE_HOOK_BIN` or `target/debug/ob-hook`; `just lint-config` builds it.
- Language-server nudges and refusals stay off unless `OVERBRIDGE_LSP_NUDGE` is set, each with its own off switch. `lsp_rules::opted_in` stays silent without `<meta>/lsp-optin/<ws>`, so no advice names a tool that would refuse.
- The LSP rule event log (`<meta>/lsp-rules/<ws>.jsonl`) never holds text.

- Treat an unreadable CPU sample as not measured and start the call.
- Keep `agent-gate` settings root-only.
- Block `guard.require-check` programs and `guard.require-check-scripts` package scripts outside `overbridge check` (`crates/ob-guard/src/suggest.rs`).
- Cap each check's threads with `check-queue.threads`, keep the nx daemon off and share one nx cache per repo (`checkEnv`).

- Block a turn that ends on a plain-text question once with `ASK_TOOL_REASON`, so the agent asks through `AskUserQuestion` and shows `waiting`.

- Keep `missing_path.rs` pure over an injected path reader.
- Record only the cause in the failure record (`error: not found (relative)`), never the path. A `gone` path under the scratch folder or a build-output folder records `gone (scratch)` or `gone (generated)`.
- Add a new cause to `missing_path.rs` with a test case.

- Add a corpus row to `tools/bench-hooks-lib.ts` for every new hook event or tool.
- Put pure logic in `tools/bench-hooks-lib.ts` and test it in `test/bench-hooks.test.ts`.
- Keep the corpus shape-only: no prompt text, Bash text or secrets.
- `just bench-status` must see equal output from `overbridge status` and `ob status`. Build `ob` in release mode first.
