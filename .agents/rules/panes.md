---
paths:
  - "crates/ob-top-run/**"
  - "crates/ob-pane/**"
  - "crates/ob-mux/src/view.rs"
  - "crates/ob-guard/src/orchestrator.rs"
  - "crates/ob-work/src/explore_sync.rs"
  - "crates/ob-work/src/app/mod.rs"
  - "crates/ob-config/src/root/bindings.rs"
  - "crates/ob-life/src/keys.rs"
  - "crates/ob-life/tests/fixtures/key-owners.json"
---

- Set pane heights in one place: record the rows a pane needs and let `fitHeights`/`planHeights` resize. The top pane sends them as the `layout fit` action; the TUI never calls `Mux.setPaneRows` or `fitHeights`. Never step a pane's own height.
- Read the tab order and focused tab through `ob_mux::view`. Poll fully only on the focused tab. Write a frame only when it changed.
- Add a new PR stage once, in `crates/ob-prlist/src/stage.rs`, and its look in `crates/ob-prs-cmd/src/stage.rs`; the `@prs` sections, `next` column, footer keys and sidebar badge all read them.
- Keep `@prs` keys `m y u R A` in the pane (`action_for_key`), not in the shared key table `crates/ob-life/src/keys.rs`, whose keys top-panel buttons must avoid.
- Implement `PrView.scroll` for a view that draws more lines than rows.
- Act on `ownRow`, never a stack's summary row.
- Let `prs act ready|no-auto` expand a stacked PR to every layer, and `merge|auto` act on its bottom layer only, moving it off a merged base first, so each frontend sends one call and shows one result.
- Keep pure parts unit-tested; put tty loops in the `*-run` crates.

- Return `true` from `Pane::animated` while the pane draws a frame that depends on the clock; the loop then repaints every 100 ms without calling `tick`. Never shorten a tick to animate. Pass the host's clock to the renderer, never a cache's write time.

- A pane with an approval or confirm key never reads a paste as keys: an `ob_pane::Pane` returns `true` from `drops_pastes`, and a pane with its own loop writes `PASTE_ON` and splits each read with `ob_termtext::Paste`.
- Pad every row to the full width. Neither `frame()` nor the painter clears a line.

- Start an orchestration tab's name with `@` so it never matches `NAME_RE`.
- Count digits for workspaces only. Orchestration cards have no digit or glyph and are one line.
- Check `isOrchestrationTab` in every removal path.
- Keep the orchestrator guard an allow list that fails closed. `OVERBRIDGE_TAB` without `OVERBRIDGE_NAME` selects it.
- Route a PR request to the workspace already claiming its head branch, and start a workspace only when none holds it.
- Move the `@explore` checkout only while it is clean and on the default branch's history.
- Count `EXPLORE_TAB` as a port holder in `crates/ob-work/src/app/mod.rs`.

- Add a pane key as a constant or in a `Keyset`, then in `PANES`/`SUBVIEWS` if it has neither. `crates/ob-sidebar/tests/help_keys.rs` checks the sidebar's.
- When a pane gains a key, update `crates/ob-life/tests/fixtures/key-owners.json` and `crates/ob-life/src/keys.rs` together.
- Refuse a clashing binding in the root `config check` and `config set` (only new clashes). Only warn in a repo's `config check`.
- Run a `run` binding as a `sh -c` child in its own process group under `bounded`. Read stderr only briefly past exit so a backgrounded process never holds the pane.
- A `send` puts its text in the target's inbox; never type it into a pane. Refuse one to a missing or iceboxed workspace. An orchestration tab that runs an agent (`runs_agent`) takes one with no workspace record.
- Read the bindings block at pane start and when the file mtime moves, never on a draw.
- Add a bound-key legend to a pane's own legend. The sidebar lists bindings in the help panel.
