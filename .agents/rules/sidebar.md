---
paths:
  - "crates/ob-termtext/**"
  - "crates/ob-hook/src/prompt.rs"
  - "crates/ob-state/src/progress.rs"
  - "crates/ob-view/src/progress.rs"
  - "crates/ob-decor-run/src/decorators*.rs"
  - "test/fixtures/config-corpus.json"
  - "crates/ob-work/src/inbox/**"
  - "crates/ob-fs/src/inbox.rs"
  - "crates/ob-inbox/src/**"
---

- Group workspaces only through `ob_state::group_of`/`rank_of`/`order` (`crates/ob-state/src/group.rs`). Add a state as a row in `Group::ALL`, its `key`, `label`, `look` and `block`, with a case in the table tests. Never add a second derivation in `ob-view`, `ob-gui` or `ob life next`.
- Add what a card does not say to the grouping as an `ob_state::Flags` field, set by `ob-view`'s sidebar. Judge a stopped workspace only with `ob_finish::GitFacts` and `ob_state::Finisher`, so every view agrees (`view_marks.rs`).
- Fold a GUI block only through `Workspaces::toggle_block` and `toggle_fold`: a folded block shows no card and stays folded when one arrives.
- Colour a group only on its header (`group_tone`): red a failure, yellow other needs-you, blue Working, dim the rest. Write every card title in one colour.
- Paint a heavy check's icon purple, on the card, on the `@perf` tab badge and in the check queue.
- Put a workspace in Working only while Claude or a subagent of it is working. A queued or running local check and a busy agent blocked on a `checking:` call are Waiting on checks; pending CI with no local check is Waiting on CI. A background shell alone is not Working.
- Keep open comment proposals ahead of a working agent: `pending` outranks the headline in `group_of`.

- Show the check kind the ticket records, which `ob_shellview::check_kind` gave with the repo's `check-kinds`; classify with it only when a ticket has none. Count a workspace's problems only with `ob_state::problem_count`.
- Add a new progress stage to `ob_state::Stage` (its `ALL` table and `progress_of`).
- Add a new status goal to `goal_of` in `crates/ob-hook/src/prompt.rs` with a case in its table test.
- Write progress facts only under the mkdir lock, and let stage tracking (`obd`'s `StageNotes`) try the lock once per turn and never wait.
- Append to a history file with `ob_history::store::append_record`, which cuts the file to its newest half past 4 MiB.
- Key check outcomes by repo and redacted command. A failure is covered only by a later pass in the same repo of the same check family (`check_family` in `ob-state`: the tool and its verb or target, the whole command for an unknown tool). A reused pass records like a run.
- Record a `check-scope` refusal under `refused`, never as a check outcome, so it moves no progress stage. Drop it from the list once a later pass of the same repo and family follows it.
- Clear the review fix cell on `review mark`, or once the fixed and skipped finding ids reach the findings count.
- Use `ICON` keys for glyph names and `COLORS` keys for colour names on cards.

- Read `decorators` only from the root `config.yml`.
- Keep `crates/ob-decor-run/src/decorators*.rs` pure and put the runs in `decorators_list.rs` and `decorators_run.rs`.
- Run a decorator only after `claimRun` takes `<meta>/decorators/<id>.lock` by `mkdir`; release a lock only for its own token and never remove it recursively.
- Strip control sequences from a decorator's `error` with `cleanText` before it reaches the footer or `ls`.
- Validate a decorator id before it reaches a path.
- Do no work at all when no decorator is configured.
- Start card decorators and record stages only from obd's `pane_run.rs`, over the served sidebar view. A view without a workspace's `top` data never moves a stage mark judged with it.
- Name a list's run `<id>@<list>` so each list keeps its own record, input, stamp and lock.
- Add a corpus case for each new decorator config rule.

- Read, parse and write the inbox only through `ob_fs::inbox`; a new category is a row of its `CATEGORIES`. Keep every append idempotent by `id`: check it with `holds`, which also knows the ids trimming removed. Only `ob_fs::inbox`'s save removes read events; never drop one elsewhere, since the handled count and the dedupe would lose it.
- Every event but `check-result` and `agent-done` needs an acknowledgement, apart from being read: only `acknowledge` sets it, on a delivered event, and an unacknowledged event is never trimmed.
- A watch message names what it is about with `regroup`. A newer one supersedes the older ones it says again (`replaced`): a conflict replaces, CI replaces per head commit, review feedback only adds. `clear_groups` supersedes those whose cause is gone. A superseded event is read and awaits no acknowledgement.
- State an event's `Sender` where it is added and its `Route` where it is marked read. Keep both keys optional on read.
- Record a finished check batch as a `check-result` event before delivering it. Keep refusal backoff (`attempts`, `retryAtMs`) on the event, since every watch tick is its own process.
- Stop delivering after `GIVE_UP_ATTEMPTS` or `GIVE_UP_AFTER_MS`; leave the event unread.
- Order unread events by priority (lower acts first), then age.
