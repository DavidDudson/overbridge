---
paths:
  - "crates/ob-sidebar/**"
  - "crates/ob-sidebar-run/**"
  - "crates/ob-termtext/**"
  - "crates/ob-hook/src/prompt.rs"
  - "crates/ob-state/src/progress.rs"
  - "crates/ob-view/src/progress.rs"
  - "crates/ob-work/src/decorators*.rs"
  - "test/fixtures/config-corpus.json"
  - "crates/ob-work/src/inbox.rs"
---

- Replay each Rust rule from its golden in `crates/ob-sidebar/tests/golden/`. Re-record a golden only when the rule itself changes.
- Draw every pane frame with `ob-termtext` boxes, so all panes share one frame.
- Keep the caller supplying the local zone's offset to `limit_rows`.
- Group workspaces only through `ob_state::group_of`/`rank_of`/`order` (`crates/ob-state/src/group.rs`). Add a state as a row in `Group::ALL`, its `key`, `label`, `look` and `block`, with a case in the table tests; never add a second derivation in `ob-sidebar`, `ob-gui` or `ob life next`.
- Fold a group only through `fold_entries` (tmux) and `Workspaces::toggle_fold` (GUI): the first card and the selected one stay, and a group that gained a card opens again. Keep the tmux folds in `<meta>/sidebar-groups.json`, beside the layout choice.
- Colour a card title only from its group (`group_tone`): red a failure, yellow other needs-you, blue working, dim the rest. Agent state colours only a card with no group.
- Keep open comment proposals ahead of a working agent: `pending` outranks the headline in `group_of`.
- Keep list rules pure. The sidebar does not read tmux or the clock directly. The `CardView` carries the clock.

- Add a new progress stage to `Stage`, `GROUP_OF`, `STAGE_LABEL` and `SECTION_STEP` in `crates/ob-sidebar/src/text.rs` and to `ob_state::Stage` (its `ALL` table and `progress_of`).
- Add a new status goal to `goal_of` in `crates/ob-hook/src/prompt.rs` with a case in its table test.
- Write progress facts only under the mkdir lock, and let stage tracking (`ob-sidebar-run`'s `StageNotes`) try the lock once per poll and never wait.
- Seed a workspace tab's diff column from its sidebar (`DiffSeeder`) only while that tab is focused and the poll read the state. Open it right of Claude once, then refocus Claude. An orchestration tab has none.
- Redraw the Rust sidebar on a change: `ob-sidebar-run`'s `wake` module wakes `ob_pane::run_woken` from the server's change stream (`ob-feed`, socket passed in by `ob`) and from `state.json`'s stamp. A wake only polls a tab that is not hidden, never replaces the timer tick (the reaper, orchestration tabs and sweep fallback run on it), and never counts as a held digit's second tick.
- Run the pane from `ob-sidebar-run`; `ob` routes `sidebar` there with no gate. Keep I/O in that crate and the rules pure in `ob-sidebar`.
- Gate the sidebar's poll with `Throttle`: the focused tab polls every tick, a hidden one every `mux.hidden-poll`. Take the focus from the shared `mux-view.json` file, never a second tmux read.
- Ping the server from the pane through `Presence` and `in_background`: the first poll, then at most every `sidebar-run.presence.every`, on a thread, never holding a poll. `ob` supplies the call (`obd_client::Client::owns_sweep`), which starts the server when none answers, since `ob-sidebar-run` sits below `obd-client`.
- Send the next-tab key as the `next` action (`obd_client::send_action`, injected by `ob` as `RunIo.next`), on a thread. Run `next` in-process only on `Sent::Unreachable` or `Sent::Refused` (an older obd does not know the action); the pane never spawns an `overbridge next` child.
- Read a pane's tunable (`[sidebar] layout`, decorator groups) from the config files in `ob-sidebar-run`, never from a constant.
- Append to a history file with `ob_history::store::append_record`, which cuts the file to its newest half past 4 MiB.
- Key check outcomes by repo and redacted command so another command passing never clears a failure.
- Publish `sidebar-digits.json` (`ob-sidebar-run`'s `Digits`) from the poll of the focused sidebar only, numbering workspaces from 1 in list order and skipping orchestration tabs. Write it only when the text changed, through `write_atomic`; keep the `@prs` panel's reader working.
- Use `ICON` keys for glyph names and `COLORS` keys for colour names on cards.

- Read `decorators` only from the root `config.yml`.
- Keep `crates/ob-work/src/decorators*.rs` pure and put I/O in `ob-sidebar-run`'s `decorators.rs`.
- Run a decorator only after `claimRun` takes `<meta>/decorators/<id>.lock` by `mkdir`; release a lock only for its own token and never remove it recursively.
- Strip control sequences from a decorator's `error` with `cleanText` before it reaches the footer or `ls`.
- Validate a decorator id before it reaches a path.
- Do no work at all when no decorator is configured.
- Name a list's run `<id>@<list>` so each list keeps its own record, input, stamp and lock.
- Add a corpus case for each new decorator config rule.

- Keep `appendEvent` idempotent by `id`. Take the `mkdir` lock around it.
- Record a finished check batch as a `check-result` event before delivering it. Keep refusal backoff (`attempts`, `retryAtMs`) on the event, since every watch tick is its own process.
- Stop delivering after `GIVE_UP_ATTEMPTS` or `GIVE_UP_AFTER_MS`; leave the event unread.
- Order unread events by priority (lower acts first), then age.
