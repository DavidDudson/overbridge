---
paths:
  - "crates/ob-sidebar/**"
  - "crates/ob-termtext/**"
  - "src/sidebar.ts"
  - "src/limits.ts"
  - "src/state-card.ts"
  - "src/progress.ts"
  - "src/progress-facts.ts"
  - "src/stage-track.ts"
  - "src/stage-stats.ts"
  - "crates/ob-hook/src/prompt.rs"
  - "test/status-line.test.ts"
  - "crates/ob-state/src/progress.rs"
  - "crates/ob-view/src/progress.rs"
  - "src/decorators*.ts"
  - "src/decor-lists.ts"
  - "crates/ob-work/src/decorators*.rs"
  - "test/fixtures/config-corpus.json"
  - "src/inbox.ts"
  - "src/inbox-store.ts"
  - "src/check-wake-run.ts"
  - "crates/ob-work/src/inbox.rs"
---

- Replay each Rust rule from its golden in `crates/ob-sidebar/tests/golden/`. Re-record a golden only when the rule itself changes.
- Draw every pane frame with `ob-termtext` boxes, so all panes share one frame.
- Keep the caller supplying the local zone's offset to `limit_rows`.
- Keep list rules pure. The sidebar does not read tmux or the clock directly. The `CardView` carries the clock.

- Add a new progress stage to `Stage`, `GROUP_OF`, `STAGE_LABEL` and `SECTION_STEP` in `src/progress.ts` and to `ob_state::Stage` (its `ALL` table and `progress_of`). Keep both cell counts equal, or `cardsFrom` drops the bar.
- Add a new status goal to `goal_of` in `crates/ob-hook/src/prompt.rs` with a case in its table test.
- Write progress facts only under the mkdir lock, and let stage tracking try the lock once per poll and never wait.
- Key check outcomes by repo and redacted command so another command passing never clears a failure.
- Use `ICON` keys for glyph names and `COLORS` keys for colour names on cards.

- Read `decorators` only from the root `config.yml`.
- Keep `decorators.ts` pure and put I/O in `decorators-run.ts`.
- Run a decorator only after `claimRun` takes `<meta>/decorators/<id>.lock` by `mkdir`; release a lock only for its own token and never remove it recursively.
- Strip control sequences from a decorator's `error` with `cleanText` before it reaches the footer or `ls`.
- Validate a decorator id before it reaches a path.
- Do no work at all when no decorator is configured.
- Name a list's run `<id>@<list>` so each list keeps its own record, input, stamp and lock.
- Add a corpus case for each new decorator config rule.

- Keep `appendEvent` idempotent by `id`. Take the same `mkdir` lock in Rust and TypeScript.
- Record a finished check batch as a `check-result` event before typing it. Keep refusal backoff (`attempts`, `retryAtMs`) on the event, since every watch tick is its own process.
- Stop typing after `GIVE_UP_ATTEMPTS` or `GIVE_UP_AFTER_MS`; leave the event unread.
- Order unread events by priority (lower acts first), then age.
