---
paths:
  - "crates/ob-ws/src/precommit.rs"
  - "crates/ob-ws/src/git_hook*.rs"
  - "crates/ob-hook/src/timing.rs"
  - "crates/ob-hook/**"
  - "mods/keep-question*/**"
  - "crates/ob-guard/**"
  - "crates/ob-shellview/**"
  - "crates/ob-inbox/src/ship.rs"
  - "crates/ob-inbox/src/store.rs"
  - "proto/fixtures/guard/**"
  - "proto/fixtures/hook/**"
  - "proto/fixtures/orchestrator/**"
  - "crates/obd-client/**"
  - "crates/ob-daemon-http/**"
  - "crates/ob-daemon-proto/**"
  - "crates/ob-hook/src/agent_gate.rs"
  - "crates/ob-hook/tests/agent_gate.rs"
  - "crates/ob-hook/src/cpu.rs"
  - "crates/ob-guard/src/suggest.rs"
  - "crates/ob-hook/src/stop.rs"
  - "crates/ob-hook/src/missing_path.rs"
---

- Dispatch `git-hook` first in `crates/ob/src/main.rs`, before any other command loads, so a git hook starts fast.
- A newly recognised hook framework is a `hook_frameworks` fact of its `ob-provider-*` crate, with a `detect_run` test case in `crates/ob-ws/src/precommit.rs`.
- Make a hook script run the repo's own hook when overbridge is gone. Give each script its own folder so a hook under another root never loops.

- Keep hook latency records in `<meta>/hook-timing/<ws>.jsonl`, never in the Claude history, so volume does not shorten it.
- Add a new hook stage with `timer.run("<name>", ...)`. Never nest stages: `dominantStage` sums them.
- Set every hook's timeout in `agentStateHooks` (`crates/ob-ws/src/agent_settings.rs`).
- Write every hook in exec form (`command` plus `args`, `[]` when it takes none), so Claude starts `ob-hook` with no shell. This needs Claude Code 2.1.139 or later: an older one drops `args`, so a bare `ob-hook` on `PreToolUse` must keep blocking.
- Register the `inbox-wait` waiter only on `SessionStart`, `UserPromptSubmit`, `Stop` and `PostToolUse`. Never move it to `PostToolBatch`: exit 2 there ends the turn, even with `asyncRewake`. Keep the `PostToolUse` one: an interrupted or failed turn after a wake has no other restart.

- Refuse `guard.local-dirs` through `ob_guard::local_dirs` on every new read or Bash path. Only a workspace whose record has `localDir` reads them, never through Bash.
- Exit 2 means block. Fail closed on internal errors, including an unreadable config.
- Read the guard config only from the root `config.yml`; never from a repo file, so a branch cannot loosen the guard.
- Keep `ob-guard` rule changes and their fixtures in one PR: a rule or reason change edits its case in `proto/fixtures/guard` by hand. `crates/ob-guard/tests/fixtures.rs` replays every case.
- Do not add imports to files the hook loads without reading the hook's load list.
- The guard reads which bot reviewers a hand-written review request is refused for from `Facts::bot_reviewers` of the registry `decide` takes. Keep such a provider listed in `crates/ob-hook/src/providers.rs`, or the refusal is lost.
- Keep `guard.lone-poll` (`lone_poll.rs`) fail-open: a `Poll` it cannot place in the transcript, or an unreadable config, is never refused by it.
- After a Claude Code upgrade, run `just harness-poll-check` on Linux. Keep `guard.lone-poll` off unless it passes: exit 1 means a hook ran on the harness's own delivery `Poll`, exit 2 that the probe showed nothing.
- A refused wait names its replacement (`overbridge wait`, a notification, `Monitor` or a background command), and a refused CI wait or long sleep prescribes the `Waiting` question (`ask_about_wait!`, and the same options in the mod's `poll-gate.mjs`). Refuse a sleep in a loop only where `ob_shellview::shell_waits_in_loop` or `script_wait` says the loop waits, never for short pauses or pacing.
- Refuse a foreground command that only watches only where `ob_shellview::shell_only_watches` says so: a new follower is a `follows` arm with a `watches` test case. Never list a build or test tool there.
- Answer a per-item `gh` read (`gh_nudge.rs`) with advice, never a refusal: it costs time, not safety.
- A rule that must see quoted scripts (`bash -c '...'`) reads `shellView`, never `pathView`.
- `backtickedData` refuses a message flag whose double-quoted value holds a backtick pair. Steer to `--body-file`, `-F` or single quotes.
- Scan every shell word that holds a `/` for a foreign path, not only rooted ones. Fail closed on a relative path after a `cd` the guard cannot resolve.
- Read a relative `ln -s` target from the link's folder (`ln.rs`), every other word from the working directory. After any command but `cd` or `mkdir`, check the target from both.
- Refuse `gh stack rebase` and `sync` while the clone's `gh-stack-rebase-state` was started outside the workspace, or does not say where (`stack_rebase.rs`): `--abort` and `--continue` act on it from any worktree.
- Refuse `git rebase` and rebasing `git pull` against a shared checkout (any path under the root outside the workspace and its scratch folder). `read-paths` never relaxes this. `crates/ob-guard/tests/no_shared_rebase.rs` fails when overbridge's own sources add a `git rebase` other than `sync-main --rebase`.
- Keep the guard's Bash rules in `BASH_RULES` and advice in `native.rs` over `proto/native-tools.json`. A dropped advice must still yield when a later rule blocks.
- Keep `guard apply|reject`, `admin` and `restart` user-only in `BASH_RULES`.
- Each workspace's scratch folder (`wsTmpPath`) is readable and writable by that workspace only. `removeWorkspace` deletes it.
- Any new path that removes or lists workspaces must skip admin workspaces (`isAdmin`).

- Keep `ob-hook` free of a tokio runtime. It reaches the daemon through `ob-daemon-proto` and `obd-client`, never `obd`; never start a runtime in it, because it runs on every tool call. Keep `obd` a dev-dependency of `obd-client`.
- Exit 0 from the recording hook on every failure, unknown event and non-object payload. Only the guard path exits 2.
- Start a login outage only from `StopFailure` with `authentication_failed`, and end it through `ob_fs::login::recover`. While `ob_fs::login::expired`, wake, start and deliver to no agent; only reopening the focused Claude pane stays. Never read a credential.
- Deliver the inbox as `additionalContext` to Claude's main session only, never a subagent, and wake an idle one with the `asyncRewake` `inbox-wait` hook. It marks events read only while its Claude is alive and no newer waiter replaced it.
- Sign a ship request only with `ob_inbox::push_typed` for a person's key press (it signs nothing under an agent) or `ob_inbox::store::push_typed` for the daemon's `ship-request` action, never from a command an agent can run (`send`, `inbox push`). A delivery that holds a valid one starts with `VERIFIED_SHIP`.
- Keep writing the waiter's pid to `<meta>/inbox/<ws>.waiter`: a running one says the session can be woken, and the watch restarts one that has none. An empty file marks a restart already asked for.
- `obd-client` is blocking and std-only. Every failure returns `None`/`false` so the caller takes its own path. Never panic or block past `timeout + 200 ms`.
- Throttle server starts to one per 30 s across clients, by the mtime of `<meta>/server.start`. The throttle is spent even when the spawn fails.
- Register a hook event for every way an open call or subagent marker in `calls.rs` and `session.rs` ends, refusals, interrupts and kills included.
- Keep the recording order in `run.rs` and the file formats and key order in `state.rs`, `history.rs`, `edits.rs`, `classify.rs`: other readers parse them.
- Replace a nudge rule's text and its case in `proto/fixtures/nudge/corpus.json` together; `src/corpus_tests.rs` replays every case. The corpus is edited by hand.
- A new hook event or output file needs a case in `proto/fixtures/hook`; `tests/fixtures.rs` replays it byte for byte (times and ids masked).
- A new nudge gets its own `OVERBRIDGE_NO_*` switch through `Env::is_off(Nudge)`.
- Every hook-side network call has a time limit (`POST /gh/invalidate` 800 ms). The guard answers after 20 s (`GUARD_DEADLINE_MS`): a read-only tool proceeds with a note, anything else is blocked.
- A guard payload that is not a JSON object blocks.
- Hold a `Stop` on open tasks (`hold.rs`, `ob_task::open`) at most three times per chain, also while `stop_hook_active` is true. Let it through while a check, background shell or subagent is out, in plan mode, on a live `localReview` or `cleanup` mark (`mark_live`), or under `OVERBRIDGE_NO_TASK_HOLD`. Also let it through when the count cannot be written.
- Ask once per workspace (`agent/<ws>.markask`) on a `Stop` whose claims are all `task/` branches with no PR, no mark and no open task, under the same conditions as the task hold. Without a mark no sweep removes it.
- The other blocks that end `Stop` (`take_compact_restart`, `asked_in_text`) apply only when `stop_hook_active` is false. `asked_in_text` also needs `OVERBRIDGE_NAME`; keep its regexes in `crates/ob-hook/src/stop.rs`.
- Strip escapes before redacting only with `ob_termtext::strip_ansi_for_redaction`, never an own pattern.
- Secrets in typed text are blanked by `redact_output` before `<meta>/human-input` is written (0600). Never store prompt text anywhere else. `AskUserQuestion` wording is blanked the same way before `<meta>/asks` is written (`asks.rs`).
- Run the `guard hook` tests with `OVERBRIDGE_HOOK_BIN` or `target/debug/ob-hook`; `just lint-config` builds it.
- Language-server nudges and refusals stay off unless `OVERBRIDGE_LSP_NUDGE` is set, each with its own off switch. `lsp_rules::opted_in` stays silent without `<meta>/lsp-optin/<ws>`, so no advice names a tool that would refuse.
- The LSP rule event log (`<meta>/lsp-rules/<ws>.jsonl`) never holds text.

- Treat an unreadable CPU sample as not measured and start the call.
- Keep `agent-gate` settings root-only.
- Release a gate reservation only from the `SubagentStart` of the same workspace and agent type, after its marker is written.
- Block `guard.require-check` programs and `guard.require-check-scripts` package scripts outside `overbridge check` (`crates/ob-guard/src/suggest.rs`).
- Cap each check's threads with `check-queue.threads`, keep the nx daemon off and share one nx cache per repo (`checkEnv`).

- Block a turn that ends on a plain-text question once with `ASK_TOOL_REASON`, so the agent asks through `AskUserQuestion` and shows `waiting`.
- Mark a workspace unanswered (`ob_guard::unanswered`) on a question that timed out (`tool_response.afkTimeoutMs`) or a plain-text question that offers no ship. Only an answered `AskUserQuestion`, a verified ship request or a typed prompt clears it (a scheduled firing is told apart by the transcript's `turnOrigin`), and the guard refuses every way of shipping meanwhile.
- Keep a question asked from a script open outside it: `mods/keep-question` answers a `repl_` call and asks from a `$.ui.ask`, and `mods/keep-question-form` restores the input and submits the answers. They stay two plugins, since a plugin's hooks never see its own calls.
- While a held question (a `toolu_plugin_` call) is on screen, mark the workspace unanswered, keep the card `waiting` through a `Stop` and never block that `Stop`.
- Record a question that can no longer be answered as `unanswered` in `<meta>/asks`: timed out, closed held question, or a held question still open at a `startup` or `resume` `SessionStart`, which also wakes the agent to ask it again. Never sweep another open row: old logs hold many that were settled.
- While a card waits on `AskUserQuestion`, only that tool's own `PostToolUse`, a new prompt or a turn end may leave `waiting`. A script's or subagent's other calls finish while the question is open.

- Raise a permission prompt, never a block, for an agent's `start` or `new` past `max-workspaces` (`crates/ob-guard/src/capacity.rs`); a block wins over it. For those calls only, the hook takes the limit from `<meta>/capacity.json`, never folding the history into it, and counts active workspaces with `ob_fs::capacity::active`, which reads state, the check queue, agent records and subagent markers, never history.

- Keep `missing_path.rs` pure over an injected path reader.
- Record only the cause in the failure record (`error: not found (relative)`), never the path. A `gone` path under the scratch folder or a build-output folder records `gone (scratch)` or `gone (generated)`.
- Add a new cause to `missing_path.rs` with a test case.

