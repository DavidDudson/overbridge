---
paths:
  - "crates/ob-watch/**"
  - "proto/fixtures/watch/**"
  - "crates/obd/src/watch_*.rs"
  - "crates/obd/src/webhook*.rs"
  - "proto/fixtures/webhook/**"
  - "crates/ob-work/src/silence.rs"
  - "crates/ob-work/src/prs_triage.rs"
  - "crates/ob-stacks/**"
---

- Keep the watch rules pure over injected facts. Put I/O in the `watch_*.rs` files of obd and ob-life.
- Change a rule and `proto/fixtures/watch/cases.json` together by hand. `crates/ob-watch/tests/golden.rs` replays it.
- Mutate `State` in `claim_watch` and `take_single_flight` only inside the caller's `ob_fs::update_json`. Keep `State.watch_pid` so ticks stay single-flight.
- Read PRs from the @prs list cache in a tick, never with a per-PR `gh` call.
- Fire a retarget once per head for a PR whose base branch's newest PR merged (`parentMerged`), drafts included; the agent retargets, the watch never does.
- Fire a trigger once per bot activity, head and thread count. A webhook never bypasses `triggersFor`.
- Send a bot thread's text into a task digest, never a human's. Keep the digest on one line.
- Nudge through the workspace's inbox. Never reopen or recreate a workspace to nudge. Restart a session only when no inbox waiter can wake it: once, and never one that is working or focused.
- Thaw an iceboxed workspace only through the inbox: senders write an event and the `inbox-wake` effect alone thaws it. Which events thaw it is decided in `crates/ob-watch/src/wake.rs`. Delivering a task may still reopen the tab of one that is not iceboxed.
- Every layer of a stack belongs to the workspace that claims any layer.
- Keep the `watch.nudge*` keys in step with `config.schema.json` and the README.
- Keep the root `watch` block root-only.
- Add a wait condition as one `WaitKind` variant, its form in `parse_wait` and its arm in `wait_verdict` (`crates/ob-watch/src/waits.rs`). Refuse one already met; end a workspace's waits with one inbox event, then clear them all.
- Drop a `blocked:` cleanup mark only when its reason says nothing but the `#n`s it waits on (`cleanup_mark.rs`) and each was read as closed or merged.

- Size every steady `gh` read for 20+ sessions on one 5,000-point GraphQL budget.
- Read default-branch CI for the GUI and `ci main` only in the tick (`main_ci.rs`): every registered GitHub repo, one GraphQL query, at most once per 5 minutes, into `<meta>/main-ci.json` (`repos`: claimed, the only ones the sidebar draws; `others`: the rest; `bare`: repos whose head has no check). Ask for the commit history in that same query, never one per repo, and keep it out of the watch's red-check query. Name a breaking merge only with a pass older than it. `/view/repos` draws them all and says no CI only for a `bare` one. Views read that file and never call `gh`.
- Read what is merged and not released only in the tick (`unreleased.rs`): the repos with a `release.start`, one GraphQL query, at most once per 5 minutes, into `<meta>/unreleased.json`. A repo the read cannot judge keeps no `pending` list, so no view can say everything is out.
- Refresh the `@prs` lists through the server (`POST /refresh/prlist/<kind>`) so the rate-limit pause applies.
- Run the one-point probe before a full list read. Read in full only when the probe count changed or the rows are `FULL_MAX_AGE_MS` old.
- Poll CI with `overbridge pr checks`, never `gh pr checks`. Keep skills on it.
- Treat any unusable conditional-poll answer as a cue to run the plain path.
- Keep the webhook receiver on by default, loopback-only and root-only. Take the secret from `secret-env` or `secret-command`, else generate it into `<meta>/webhook-secret` (0600); never read it from config.
- Never import the receiver from the hook.
- Keep `config.schema.json` and the README's Webhooks paragraph in step with `WEBHOOK_EVENTS`.

- Keep `silenced.json` and `mentions.json` writes byte-identical in `crates/ob-work/src/silence.rs`. Keep each item's place.
- Never overwrite a file you cannot parse.
- Write `mentions.json` only from `silence refresh`. Record a scan the server tried and failed as failed.
- Let silence mute badges only. It never stops a watch.
- Keep `silence-*` goldens in `crates/ob-work/tests/golden/` in step with the rule.

- Read gh-stack catalogs only through `ob-stacks`. An unreadable catalog is a `StackError` so a claim never fails open.
- Widen a claim to every layer of its stack with `cover`.
- Pick a branch's holder as the first workspace in name order whose claim overlaps.
- With no tmux installed the tick runs without a session, and a live supervisor pid stands for the agent pane (`MuxFacts::agent_up`), the workspace the window shows counts as focused, and the review pass is off.
- Send each `deliver` and `nudge` effect with its `causes`; each cause opens or reopens its task. An effect without `causes` opens none.
