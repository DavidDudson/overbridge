# Decision record: workspace state machine

Status: accepted, 2026-12-18. Replaces the ad-hoc derivations of a workspace's status, lane, progress bar and "needs you" label.

## Context

A workspace's state is derived in several places that disagree (inventory below). The user-visible problems:

1. The progress bar (`src/progress.ts`) and the status labels (`laneOf`, `statusFor` in `src/sidebar.ts`) read different facts, so a red bar can sit under a `stopped` card.
2. `needs you` is one bucket: a hook `waiting` (permission, question or plan approval, indistinguishable), `bg` done, `done` without a finished verdict, a fault, a failed cleanup, unsaved work.
3. A check waiting or running in the check queue is only visible when nothing outranks it.
4. A card holds one lane. `working` hides a pending comment approval (a pending proposal even rewrites `busy` to `waiting`, `src/sidebar.ts` `readAgentDetail` path), and `checking` hides a PR waiting on a reviewer.

## Inventory

| Source | Signal | Feeds | Label today |
|---|---|---|---|
| `ob-hook/src/state.rs` | hook events to `empty idle busy done bg waiting end` | agent file | `needs input`, `working`, `finished`, `background tasks`, `idle`, `ended` |
| `src/sidebar.ts` (agent detail) | pending proposals force `waiting` | card state | `needs input · N proposals` |
| `src/sidebar.ts` `wantsYou`, `laneOf` | state, finish verdict, section, checks, fault | lane, counts, frame title, `a` key | `needs you`, `checking`, `waiting`, `watching`, `working`, `stopped`, `awaiting local review` |
| `src/sidebar.ts` `flaggedStatus`, `statusFor` | fault, cleanup error, sweep block, unsaved, local review, cleanup mark, idle hint, asleep | status line | `error:`, `cleanup failed`, `unsaved work`, `review:`, `ready for cleanup` |
| `src/progress.ts` `progressOf` | phase file, check outcomes, last mob-review, PR cache, busy | bar cells, `section:step` | 16 `Stage` labels |
| `src/task-status.ts`, `ob-work/src/phase.rs` | `overbridge phase plan\|implement\|mob-review`, `--clear`, layer | bar | `implement (stack 2/3)` |
| `src/top.ts` `PrStatus` | merged mergeable failing conflict pending blocked closed unknown | top, PR chips, bar | same words |
| `ob-watch/src/need.rs`, `trigger.rs` | conflict, ci, threads, behind, blocked | agent nudge | prompt text |
| `src/watch.ts`, `ob-work/src/pr_status.rs`, `prs_triage.rs` | watching, paused, stuck (three derivations) | sidebar Watching, `pr-status`, triage | `watching`, `paused`, `stuck`, `pickup` |
| `ob-localreview/src/mark.rs`, `IceboxReason` | local review mark, frozen/blocked/paused/check-wait | section LocalReview | `review: <summary>` |
| `ob-checkq/src/ticket.rs` | tickets running or waiting for a workspace | `e.checks` | `checking N`, `waiting N` |
| `ob-view/src/sidebar.rs` | raw agent file, `iceboxed`, `blocked` booleans | GUI | nothing derived (GUI recomputes) |
| `src/card-look.ts`, `src/decorators.ts` | tints, tones, pulses; `agent` and `lane` strings to decorators | colours, badges | hard-coded |
| `ob-history/src/stages.rs`, `src/stage-track.ts` | `stage` records (time, turns, tokens, checks per span) | perf tab | 16 stage names, duplicated in TS, `ob-proto`, `ob-history` |

## Collisions

- `waiting` carries no reason; the hook records only the tool name.
- A proposal turns `busy` into `waiting`; requests and local-review marks take other paths.
- `needs you` covers five unlike things and drives the counter, frame title and `a` key.
- One lane per card: first match wins and hides the rest.
- Queue state is partial; `Stage.Check` is inferred from outcome files, not the queue.
- Bar and lane disagree: a failed cell turns running only while `busy`.
- PR facts are derived three times (TS `PrStatus` and `progress.ts`, Rust `needs_of`, none in the GUI); watch/paused three times.
- The stage list is defined three times; the phase file covers 3 of 16 stages.
- Labels, glyphs and colours are hard-coded (`STATE_TEXT`, `LANE_GLYPH`, `TINTS`, `CELL_LOOK`); `docs/config-inventory-table.md` already plans `ui.sidebar.lanes`.
- CodeRabbit (`ReviewerStatus`) feeds the `AiReview`/`AiFix` cells and can read as a blocker.

## Decisions

### D1. A statechart of orthogonal regions

Each region holds exactly one state. The workspace state is the product.

| Region | States |
|---|---|
| `agent` | `working` (with action), `idle`, `blocked(permission \| question \| plan)`, `ended(clean \| unsaved)` |
| `phase` | `planning`, `implementing`, `check(queued \| running \| failed)`, `review(running \| findings)`, `shipping` |
| `ci` | `none`, `queued`, `running(done,total)`, `failed(checks)`, `green` |
| `review` | `none`, `awaiting(who)`, `changes-requested`, `approved` |
| `merge` | `none`, `draft`, `open`, `conflicted`, `behind`, `mergeable`, `queued`, `merged`, `closed` |
| `watch` | `off`, `watching`, `paused`, `stuck` |
| `pending` | a set of `{kind, count, since}`; kinds: `plan-approval`, `permission`, `question`, `comment-approval`, `request`, `review-to-read`, `stuck-failure` |

`phase`, `ci`, `review` and `merge` are separate regions because they run at once (CI green while a reviewer is awaited; a lower layer in CI while the agent implements the next). A stack workspace holds one of each remote region per claimed PR; the card shows the least advanced one, as the bar does today.

CodeRabbit is an informational chip (`ai: reviewing`, `ai: 2 comments`). It is never a `pending` kind and never a headline above running work.

### D2. A pure transition function

`step(state, event) -> Result<State, Illegal>`. `Event` is one enum: `Hook` (session start/end, Notification, PermissionRequest, Pre/PostToolUse, Stop), `Phase` (the `phase` command), `Check` (queued, started, passed, failed), `Gh` (PR opened, CI, review, mergeable, merged, closed), `Watch` (nudged, exhausted), `Mark` (proposal, request or review-ready added or resolved), `User` (approved, denied, answered).

An illegal transition returns `Err`, is logged, and leaves the state unchanged. The table test is exhaustive over region state by event kind, so a new state without a row fails the build. The state is persisted at `<meta>/wstate/<ws>.json` (versioned, written through `withState()`) and is a pure fold of the event log, so a replay reproduces it. Server, panes and GUI read it through `/view/*`.

### D3. One headline, plus chips

Priority, first match wins:

1. **Pending items.** Specific reason and count. Order: permission, question, plan-approval, request, comment-approval, review-to-read, stuck-failure. An item that freezes the agent outranks one that does not.
2. **Failures with no actor:** conflict, failed CI, changes requested, unsaved work, while the agent is not working (idle, in the background, ended or absent). While the agent works they demote to a running chip (`fixing.*`), so a conflict with a working agent headlines as working. A failed local check nobody is fixing becomes a `stuck-failure` pending item.
3. **Running activity:** agent working, local check running, CI running, mob-review running.
4. **Passive waits:** awaiting reviewer, check queued, mergeable.
5. **Rest:** watching, idle, ended.

Every other active region becomes a chip, in the same priority order, so two simultaneous states both show. The sidebar group of a card is the headline's priority class; the Orchestrator counters are per pending kind.

### D4. Labels, glyphs and colours are data

A registry maps each state and pending kind to a label, glyph and colour. Defaults are compiled in; the root `state:` config section overrides them (per-crate sections, `docs/decisions/config-per-crate.md`: the section is named for the crate, so `state:`, not `ui.state`). Glyphs are Nerd Font glyphs named after `ICON` in `src/icons.ts` (md-* names). No emoji. Adding a phase or pending kind is one registry row and one label row; consumers iterate the registry.

### D5. Where it lives

A new crate `ob-state`: pure, depending on `serde` and `serde_json` only (no workspace crate), one workspace member, so the 270-crate budget is untouched. It keeps the pub surface of `ob-proto` and `ob-view` from growing beyond what the view-model fields need; the ceilings are in `arch/arch.toml`. `ob-view`, `obd` and `ob-watch` depend on it; panes read the JSON.

The view-model gains an optional `state` object (`headline`, `chips[]`, `pending[]`) on `/view/sidebar` rows, `/view/agent/<ws>` and `/view/top/<ws>`. The change is additive, so `SCHEMA_VERSION` stays 1; existing fields stay for all of 2.x and a reader ignores unknown fields, so the GUI stacks (`gui-stack-*`) keep working.

### D6. Migration

Each consumer switches to the view-model, then its old derivation is deleted in the final layer: `laneOf`, `wantsYou`, `STATE_TEXT`, `flaggedStatus`, `progressOf` inputs, the TS `PrStatus` derivation, duplicate watch marks, the overlapping part of `needs_of`, `TINTS`, `CELL_LOOK`. `knip.json` baselines must not grow. The progress bar and `stage` history records are emitted from machine transitions; the stage list lives once. The decorator input keeps `agent` and `lane` as strings for compatibility, filled from the headline class.

## What the user sees

Glyph names are `ICON` keys.

| Scenario | Headline | Chips |
|---|---|---|
| Plan approval pending | `Hand plan to approve · #412 add retry` | |
| Working, comment awaiting approval | `Comments 1 comment to approve` (pending outranks running) | `Cog working · implement:Edit` |
| Check queued | `Hourglass check queued 2nd · implement` | |
| Check running | `PlayCircle checking lint 0:42` | |
| Check failed, agent fixing | `Cog working check:fix · lint` | |
| Check failed, agent gave up | `Hand stuck · check failed · lint` | |
| CI running while idle | `Pending CI running · 3/8` | `Watching watching`, `Idle agent idle` |
| Waiting on reviewer | `Review awaiting reviewer · alice` | `Watching watching`, `Idle agent idle`, `Ok CI green` |
| Changes requested, agent working | `Cog working` | `Alert changes requested` |
| Changes requested, agent idle | `Alert changes requested` (nudge exhausted: `Hand stuck · changes requested`) | `Watching watching`, `Idle agent idle` |
| Conflict, agent idle | `Alert conflict` (watch exhausted: `Hand stuck · conflict`, chip `Alert conflict`) | `Watching watching`, `Idle agent idle` |
| Merged and watching | `Merged merged` | `Watching watching`, `Idle agent idle`, `Ok CI green`, `Ok approved`, `BranchSync 2 layers open` |

Legend: `Hand` needs you (typed reason); `Alert` failing, nobody on it yet; `Cog` agent working; `PlayCircle` check running; `Hourglass` queued; `Pending` CI running; `Review` waiting on people; `Merged` landed; chips draw in brackets in the pane.

## Collisions with in-flight work

- `stack-panes-data-3` (top refresh in Rust): the top and prs rendering layer waits for it to merge; earlier layers add a crate and optional fields only.
- `gui-stack-views` builds worklist, prs, turns, requests and stats rows in `ob-view`: this change adds one optional field and edits none of those row types.
- `coderabbit-never-block`: the informational CodeRabbit state is a chip by D1.
- `gh-overbridge-1064` (ob-view cutover), `hard-cut-2x-cleanup`, `config-constants-audit`: not visible in `overbridge status --all` or open PRs on 2026-12-18; re-checked before each layer.

## Tests

Transition tests are table-driven from real scenarios with literal expected values. A replay test feeds event sequences recorded from `overbridge history` and asserts headline and chips. No snapshots beyond small inline ones.
