---
paths:
  - "crates/ob-armada/**"
  - "crates/ob-life/src/armada/**"
  - "plugin/skills/armada/**"
---

# Armada

- Keep every scheduling rule pure in `ob-armada`. `ob-life/src/armada` only reads facts, runs the planned actions and records each as it is done.
- Settle an item as merged only once its change is on the default branch (`ob-life/src/armada/landing.rs`), never on a `MERGED` state alone.
- Make a repeated pass with unchanged facts do nothing.
- While a focus has not landed, start and thaw only its chain (`ob-armada/src/focus.rs`); let other items fill slots only when nothing in the chain can move: stalled, blocked, or its workspace waiting on the user or iceboxed. An open PR awaiting review still counts as moving. Never stop a running workspace for it.
- Order by `(armada priority, ticket class)`, lower first, as two integers. Only among equals, order by closeness to shipping (`ob_fs::closeness`), across armadas by `ob_armada::standing`. Outside `ob-life` read it only through `ob_fs::armada_priority`: a workspace in no armada counts as the default. Never write it to a tracker or to a ticket's own priority.
- Change an armada file only through `armada/store.rs`. Run one pass at a time, under `<meta>/armada/tick.lock`.
- Never remove a name from a record's `workspaces`: `history --by cost --armada` totals it. The store fills it, and `ob_armada::refill` carries it over.
- Start workspaces by running `overbridge start` as a child with `OVERBRIDGE_NAME` unset.
- Start an item only when the server can run its agent.
- Retry a start that failed for a passing reason with backoff (`ob-armada/src/retry.rs`); stall only one that cannot pass.
- Tell the orchestrator's inbox of a stuck item that others wait on.
- Keep a gh-stack chain linear: one workspace a ticket, joined with `gh stack link`.
- Start and thaw no item while the active workspaces are at or over the ideal (`ob-life/src/capacity.rs`). An armada never asks.
- Freeze a blocked item's workspace, never remove it. Thaw it only with an inbox message.
- Behind `next_major` a pause freezes the armada's running and PR-open workspaces (`armada/shelve.rs`): ask the agent to commit and stop, freeze it at rest with the `armada-paused` reason, and let no watch effect or inbox wake start it. A resume thaws only that reason, with a message, within capacity.
- Keep the `armada` config section root-only: it starts agents unattended.
- Let a workspace's agent run only `armada ls`, `status` and `blocked`.
- Add every ticket `item create` files from a member's workspace to that armada (`armada/follow.rs`, rule in `ob-armada/src/follow.rs`), reopening a closed one. Report one that cannot be added, to the filer and the orchestrator.
- An armada with `at_once` set is the loop: its items wait on nothing, start with the plain `/loop-item` prompt, and a waiting one holds none of its places. Change what it lists only through `ob_armada::refill`.
- `armada rm` keeps the workspaces. With `--workspaces` it removes each unlanded one by the unforced `rm`, and releases those it could not remove. It never removes an admin or review workspace, or one iceboxed by anything but the armada.
- Claim a workspace for removal in the same `with_state` that checks nothing holds it (`removing`), and refuse to icebox a workspace so marked.
- Save a removal only after the workspace is released, under a renewed tick lock, so a failed start can be dropped again.
- A frozen item with no icebox mark and no agent lost its resume: start its agent.
- A frontend sends `armada rm --created <createdAt>`, so a confirmation never removes a later armada of the same name.
- Keep the armada skill asking the user before `armada create`.
- Close an armada only on `Armada::closable`: move it to `<meta>/armada/closed/` after telling the orchestrator, so no live read holds its items.
