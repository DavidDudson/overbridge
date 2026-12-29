---
paths:
  - "crates/ob-prlist/src/stage.rs"
  - "crates/ob-guard/src/orchestrator.rs"
  - "crates/ob-work/src/explore_sync.rs"
  - "crates/ob-work/src/app/mod.rs"
  - "crates/ob-config/src/root/bindings.rs"
  - "crates/ob-life/src/keys.rs"
  - "crates/ob-life/tests/fixtures/key-owners.json"
---

- Add a new PR stage once, in `crates/ob-prlist/src/stage.rs`; every view reads it.
- Act on `ownRow`, never a stack's summary row.
- Let `prs act ready|no-auto` expand a stacked PR to every layer, and `merge|auto` act on its bottom layer only, moving it off a merged base first, so each frontend sends one call and shows one result.

- Start an orchestration tab's name with `@` so it never matches `NAME_RE`.
- Count digits for workspaces only. Orchestration cards have no digit or glyph and are one line.
- Check `isOrchestrationTab` in every removal path.
- Keep the orchestrator guard an allow list that fails closed. `OVERBRIDGE_TAB` without `OVERBRIDGE_NAME` selects it.
- Route a PR request to the workspace already claiming its head branch, and start a workspace only when none holds it.
- Move the `@explore` checkout only while it is clean and on the default branch's history.
- Count `EXPLORE_TAB` as a port holder in `crates/ob-work/src/app/mod.rs`.

- When you add a key to the shared key table, update `crates/ob-life/tests/fixtures/key-owners.json` and `crates/ob-life/src/keys.rs` together.
- Refuse a clashing binding in the root `config check` and `config set` (only new clashes). Only warn in a repo's `config check`.
- Run a `run` binding as a `sh -c` child in its own process group under `bounded`. Read stderr only briefly past exit so a backgrounded process never holds the caller.
- A `send` puts its text in the target's inbox; never type it into a terminal. Refuse one to a missing or iceboxed workspace. An orchestration tab that runs an agent (`runs_agent`) takes one with no workspace record.
