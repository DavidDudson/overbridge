---
paths:
  - "crates/ob-state/**"
  - "crates/ob-view/**"
  - "crates/ob-task/**"
  - "crates/ob-proto/src/state_view.rs"
  - "crates/ob-life/src/state.rs"
---

- Read workspaces and claims from `state.json` through `ob_proto::state_view`, not by walking the JSON keys. Report a `StateError`; never turn one into a default.

- Keep `ob-state` at layer 3: `serde`, `schemars` and `ob-section` only.
- `step(state, event, at)` is pure: reject an illegal event with `Illegal` and never mutate the input.
- A new state is a row in `registry.rs` plus an item in `card.rs`.
- A `state:` config row whose key names no registry row is refused. The section is read only from the root `config.yml`.

- Keep task titles and notes (`WorkspaceState.tasks`) in workspace state, never in history, stats or perf.
- Change and sum up a task list only through `crates/ob-task`.
- Mutate claims only through `withState()` (lockfile plus atomic rename; a throw writes nothing).
- Keep generated files (`<ws>/.claude/settings.json`, `<ws>/CLAUDE.md`, layout) idempotent; they come from `crates/ob-ws`.
- Change only the one key in `~/.claude.json` and write it with an atomic rename; Claude rewrites that file while running. Trust workspace folders only.
- Read gh-stack's catalog in `crates/ob-stacks`; claims cover whole stacks via `cover()`.

- Choose a workspace's agent once, at creation: `start --agent`, else the first matching root `agent-rules` entry, else root `agent`. Store it in `WorkspaceState.agent`; read it with `agentOf`. Keep that `start` order.
- Read `Provider.facts` only when `agent-rules` exist.
- Mark an admin workspace with `WorkspaceState.admin`. The reaper, merge sweep, watch, top Cleanup and cleanup report skip it. `isAdminWorkspace` also stops `overbridge request` decisions.

- Derive workspace status, lane, progress and "needs you" only from `ob-state`. Add no second derivation in a view or GUI.
- Model state as orthogonal regions (`agent`, `phase`, `ci`, `review`, `merge`, `watch`) plus a `pending` set. Add a state as a region state, not a new bucket.
- Requested changes lead a card only while the agent is at rest; any work or wait outranks them and they stay a chip.
- Change state only through the pure `step(state, event) -> Result<State, Illegal>`. Return `Err`, log it and keep state on an illegal transition. Cover every region state by event kind in the table test.
- Derive state at read time by folding facts or history lines through `step` (`derive`, `replay` in `crates/ob-state/src/adapt`). Persist no state file of its own.
- Pick the headline by priority: pending items, then failures (only at rest: no working agent, background shell, queued or running local check or CI), running activity, passive waits, rest. Show every other active region as a chip.
- Treat CodeRabbit as an informational chip. Never make it a pending kind or a blocker headline.
- Add a label, glyph and colour as a registry row; consumers iterate the registry. Use Nerd Font glyphs from the registry in `crates/ob-worklist/src/look.rs`. No emoji.
- Keep `ob-state` pure: depend on `serde` and `serde_json` only.
- Add view-model fields optionally (`state` on `/view/*`); keep `SCHEMA_VERSION` unchanged.
- Fill decorator inputs `agent` and `lane` as strings from the headline class.
- Write transition tests as tables with literal expectations; add replay tests from recorded history.
- Keep a review comment's outcome only on its triage task (`Task.comments`). A fix task is met with `--commit`; a declined comment keeps its reason.
- Change a task list only through `ob_task` under the state lock (`ob_inbox::change_tasks`). Ask for a task from an event through `ob_inbox`, keyed by a `source` that repeats for the same problem.
- Keep `Task.automated` true on a task an inbox message opened, unless the person sent it.
