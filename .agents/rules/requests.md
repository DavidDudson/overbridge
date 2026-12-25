---
paths:
  - "crates/ob-request*/**"
  - "crates/ob-guard/src/rm_allow.rs"
  - "crates/ob-guardprop/**"
  - "crates/ob-propose/**"
  - "crates/ob-propose-ui/**"
---

- Keep the hard deny list in `crates/ob-request-policy`; `tests/golden.json` replays the recorded verdicts. Entries in `request.allow` must pass `programVerdict` at config parse.
- Take a denial note only from the person deciding (`request-deny`'s `note`), keep it on the record as one capped line, leave it out of audit and history, and give it to the agent with the denial (request reply and permission prompt).
- Treat sudo as `manual`: show it, never run it.
- Keep the `request` config block root-only.
- Run an approved argv with no shell, a scrubbed env and git hardening via `GIT_CONFIG_*`. Re-judge policy at run time. Bind approval to the digest the user saw.
- Show the user only text built by `ob-request-cmd`'s view, never model-drawn text.
- Store requests in `<meta>/requests/<id>.json` (0600, atomic, one mkdir lock, digest-verified on read). Only `ob-request` writes them.
- Treat a turn as tainted when watch or teammate prompts or outside reads fed it; no origin record means tainted.
- Redact output before cutting it. A pattern that fails to compile withholds the output.
- Record request history by program name only, never arguments or reason.
- `request` commands that approve, deny, ls, show, grants or revoke refuse under an agent and need a TTY and a confirm.
- `request.prompts` (root-only, default off) adds the `permission-gate` hook. Approving a `kind: "permission"` request allows once and runs nothing.
- The orchestrator guard may allow `overbridge rm <ws>` only for a live-marked, clean workspace (`rm_allow.rs`).

- Show each proposal's target folder (`dir`) in the review header, so the user sees where an approval applies.
- Write proposal store files 0600 in a 0700 folder, atomically by rename, with at most 20 open proposals.
- `guard apply` and `reject` refuse under an agent (exit 77), in an admin workspace and off a TTY. Show the diff, confirm, then re-check the file is unchanged before the rename.
- Keep the `propose` batch file shape (`{v:1,nextId,proposals,waiter?}`) in step with the panes that read it. Record no pane PID in it: obd hosts the review pane as session `propose-<ws>` (`ob_pty::propose_id`), and `propose review` reads whether that session runs from `GET /session`.
- `propose` is MCP-only plus the user-typed `propose open`.
- Take the proposal store lock with `ob_fs::StateLock` (`store.rs`), the one lock scheme the shared state files use.
- Change goldens in `tests/golden` by hand in the same PR as the behaviour change.
