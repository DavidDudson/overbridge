---
paths:
  - "src/context-track.ts"
  - "src/context-stats.ts"
  - "src/usage.ts"
  - "test/context-track.test.ts"
  - "crates/ob-turn/src/context.rs"
  - "src/log.ts"
  - "src/log-run.ts"
  - "src/engine-error.ts"
  - "crates/ob-config/src/root_logs.rs"
  - "crates/ob-work/src/skill.rs"
  - "crates/ob-work/tests/golden/skill-begin*"
  - "crates/ob-work/tests/golden/prereqs-missing.txt"
  - "crates/ob-work/src/item/**"
  - "src/pm/**"
  - "crates/ob-work/tests/golden/item/**"
---

- Keep `context-track.ts` pure and importing `json.ts` only; the hook loads it.
- Never store prompt or command text in a context record. Keep a memory file's path shortened to `~/`.
- Give each context column one entry in `callColumns`, `RECENT_COLUMNS` and `COMMAND_COLUMNS`.
- Add a new load source to `loadsOf` with a case in `test/context-track.test.ts`.

- Keep `log.ts` pure over injected `LogFs` and clock; it imports `request-redact.ts` only. Never import it from the hook.
- Call `reportError(component, err, ctx)` in every `catch` that swallows an error in periodic work; never drop it silently.
- Make loggers never throw, and never delete a running process's open files when pruning.
- Keep `config.schema.json`'s `logs` and the README in step with `LOGS_KEYS`.

- Add a new `skill begin` step to `begin` with a golden case in `crates/ob-work/tests/golden`.
- Keep `begin` read-only. Print one JSON line and exit 0 at a failing step (`{ok:false,step,error,done,next}`); a bad command line is `overbridge: <message>` on stderr and exit 1.

- Give providers and apps injectable runners so tests never need `gh`, `jira` or real processes.
- Pin each write-side provider command line in `write_tests.rs` over a recording `Cli`.
- Skip a completed step in `item close` on rerun; on a stopped step print `{ok:false,step,done,error,next}` and exit 1.
- Find a gap item by its `[overbridge-gap-of: <id>]` marker before filing a new one.
- Take the item id from a branch name only through `ob_ws::item_id_of`.
- Keep a 60 s limit on every provider process.
