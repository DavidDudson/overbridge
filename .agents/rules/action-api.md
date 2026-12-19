---
paths:
  - "crates/ob-action/**"
  - "crates/obd/src/action_run.rs"
  - "crates/obd-client/src/action.rs"
  - "crates/ob/src/main.rs"
---

- Make every mutation a frontend can ask for an `ob_action::Action` served by `POST /v1/action`; a frontend forwards, it never writes state or runs git, gh or tmux itself.
- Bump `ob_action::SCHEMA_VERSION` when a request or response field changes meaning. The daemon refuses another version with a 409 and runs nothing.
- Refuse in `ob_action::refuse` and `argv`, before anything runs: unknown action or argument, a word that starts with `-`, a missing key or client id. Add a case for each new refusal.
- Add a new action as an `Action` variant, an `argv` arm, a `from_words` arm and a round-trip case. A word is `is_word`; free text goes through `text`.
- Give every request an idempotency key: the first run is the only run, and the daemon answers a repeat with the first answer. A key that is still running answers `running`.
- Run an action by starting `overbridge` with `OVERBRIDGE_ACTION_LOCAL=1`, so the child runs locally and never forwards back. `obd` hosts the route only when started with `--action-arg`.
- Forward from a frontend with `obd_client::send_action`. `Sent::Unreachable` (no daemon, or no route) runs the command in-process; `Sent::Refused` and `Sent::Indeterminate` (a timeout, a 5xx or a garbled answer, when the daemon may have run it) are final and never retried locally.
- Test a sharing scenario with two clients and one key against the real `action_run::answer`; fake only the command it runs.
