---
paths:
  - "crates/ob-turn/src/context.rs"
  - "crates/ob-config/src/root_logs.rs"
  - "crates/ob-work/src/skill.rs"
  - "crates/ob-work/tests/golden/skill-begin*"
  - "crates/ob-work/tests/golden/prereqs-missing.txt"
  - "crates/ob-workitem/src/**"
  - "crates/ob-workitem/tests/golden/item/**"
  - "crates/ob-tickets/**"
  - "crates/ob-provider-github-issues-run/**"
  - "crates/ob-provider-jira-run/**"
---

- Never store prompt or command text in a context record. Keep a memory file's path shortened to `~/`.
- Give each context column one entry in `callColumns`, `RECENT_COLUMNS` and `COMMAND_COLUMNS`.
- Add a new load source to `loadsOf` with a case in its table test.

- Call `reportError(component, err, ctx)` in every `catch` that swallows an error in periodic work; never drop it silently.
- Make loggers never throw, and never delete a running process's open files when pruning.
- Keep `config.schema.json`'s `logs` and the README in step with `LOGS_KEYS`.

- Add a new `skill begin` step to `begin` with a golden case in `crates/ob-work/tests/golden`.
- Keep `begin` read-only. Print one JSON line and exit 0 at a failing step (`{ok:false,step,error,done,next}`); a bad command line is `overbridge: <message>` on stderr and exit 1.

- Give providers and apps injectable runners so tests never need `gh`, `jira` or real processes.
- Pin each write-side provider command line in `write_tests.rs` over a recording `Cli`.
- Skip a completed step in `item close` on rerun; on a stopped step print `{ok:false,step,done,error,next}` and exit 1.
- Find a gap item by its `[overbridge-gap-of: <id>]` marker before filing a new one.
- Take the item id from a branch name only through `ob_config::item_id_of` (`ob_ws` re-exports it).
- Put a tracker's id shapes, links, CLI argument words, reply parsing and name in its `ob-provider-*-run` crate. Keep `ob-tickets` to what every tracker shares (ports, `Tickets`, name templates), free of I/O and with no tracker's name in it.
- A read, write or id rule that differs per tracker is a port or data: a struct naming its `project-management.name`, implemented in `ob-provider-github-issues-run` and `ob-provider-jira-run`, and injected by a binary's `src/providers.rs` (`ob_tickets::StatusProvider`, `ob_tickets::ReplyProvider` and `ob_refresh::worklist_link::LinkProvider` are three). Never add a per-tracker type, variant or module to an engine crate.
- Keep a 60 s limit on every provider process.
