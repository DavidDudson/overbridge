---
paths:
  - "crates/ob-state/**"
  - "src/state.ts"
  - "src/scaffold.ts"
  - "src/layout.ts"
  - "src/claude-trust.ts"
  - "src/stack.ts"
  - "test/run.ts"
  - "test/helpers/**"
  - "test/e2e-*.test.ts"
  - "src/agy.ts"
  - "src/send.ts"
  - "src/admin.ts"
  - "crates/ob-view/**"
  - "crates/ob-sidebar/**"
  - "src/sidebar*.ts"
  - "src/progress.ts"
---

- Keep `ob-state` at layer 1: `serde`, `schemars` and `ob-section` only.
- `step(state, event, at)` is pure: reject an illegal event with `Illegal` and never mutate the input.
- A new state is a row in `registry.rs` plus an item in `card.rs`.
- A `state:` config row whose key names no registry row is refused. The section is read only from the root `config.yml`.

- Mutate claims only through `withState()` (lockfile plus atomic rename; a throw writes nothing).
- Keep generated files (`<ws>/.claude/settings.json`, `<ws>/CLAUDE.md`, layout) idempotent; they come from `src/scaffold.ts` and `src/layout.ts`.
- Change only the one key in `~/.claude.json` (`claude-trust.ts`) and write it with an atomic rename; Claude rewrites that file while running. Trust workspace folders only.
- Run tests through `just test [files]` (`test/run.ts`). It sets a temp `OVERBRIDGE_ROOT`, Claude config and agy settings and clears `OVERBRIDGE_NAME`, `TMUX*`; `test/helpers/isolate-env.ts` refuses a plain `bun test`.
- Drive e2e tests through `useE2e` in `test/helpers/e2e.ts`. Keep each `test/e2e-*.test.ts` under about 400 lines.
- Read gh-stack's catalog in `src/stack.ts`; claims cover whole stacks via `cover()`.

- Choose a workspace's agent once, at creation: `start --agent`, else the first matching root `agent-rules` entry, else root `agent`. Store it in `WorkspaceState.agent`; read it with `agentOf`. Keep the TypeScript and Rust `start` order identical.
- Read `Provider.facts` only when `agent-rules` exist.
- Give an agy workspace its own files: `AGENTS.md`, `.agents/hooks.json`, skills copied into `.agents/skills/` (agy ignores paths outside the workspace and symlinks), and an entry in agy's `trustedWorkspaces`. Tests set `OVERBRIDGE_AGY_SETTINGS`.
- Reach agy by typing into its agent session (`send`), since agy has no `SendMessage`.
- Mark an admin workspace with `WorkspaceState.admin`. The reaper, merge sweep, watch, top Cleanup and cleanup report skip it. `isAdminWorkspace` also stops `overbridge request` decisions.

- Derive workspace status, lane, progress and "needs you" only from `ob-state`. Add no second derivation in a pane, view or GUI.
- Model state as orthogonal regions (`agent`, `phase`, `ci`, `review`, `merge`, `watch`) plus a `pending` set. Add a state as a region state, not a new bucket.
- Change state only through the pure `step(state, event) -> Result<State, Illegal>`. Return `Err`, log it and keep state on an illegal transition. Cover every region state by event kind in the table test.
- Persist state as a fold of the event log at `<meta>/wstate/<ws>.json`, versioned, written through `withState()`.
- Pick the headline by priority: pending items, then failures with no actor (only while the agent is not working), running activity, passive waits, rest. Show every other active region as a chip.
- Treat CodeRabbit as an informational chip. Never make it a pending kind or a blocker headline.
- Add a label, glyph and colour as a registry row; consumers iterate the registry. Use Nerd Font glyphs named after `ICON` in `src/icons.ts`. No emoji.
- Keep `ob-state` pure: depend on `serde` and `serde_json` only.
- Add view-model fields optionally (`state` on `/view/*`); keep `SCHEMA_VERSION` unchanged.
- Fill decorator inputs `agent` and `lane` as strings from the headline class.
- Write transition tests as tables with literal expectations; add replay tests from recorded history.
- Keep `ob-sidebar` pure over `ob-proto` and `ob-view`; add no card models of its own. Record goldens from the TS renderer before porting a layer.
