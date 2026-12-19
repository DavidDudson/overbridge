# Decision record: the terminal sidebar and the Bun pane renderers

Status: proposed, 2026-12-19. Verified against `origin/main` at 5b0e1bc81.

## Context

`src/sidebar.ts` is 2,524 lines. Its direct helpers (`sidebar-card`, `-history`, `-keys`, `-layout-choice`, `-motion`, `help-panel`, `help-keys`, `binding-controller`, `bindings`, `bindings-run`, `decorators`, `decorators-run`, `prompt`, `state-card`, `card-look`, `tab-badge`, `gauge`, `limits`, `cleanup-log`, `auto-remove`, `stage-track`, `sweep-trigger`, `watch-trigger`) add about 3,000 lines; its seven test files are about 1,900. The other Bun renderers are `top.ts` + `top-run.ts` (2,175), `history.ts` (1,738), `check-queue.ts` (1,032) and `focused-diff.ts` (1,319, the diff family, owned elsewhere).

What already exists in Rust on main:

- `crates/ob-view`: the sidebar's card model (`sidebar.rs`), progress, top, turns, the cache readers. It is the server's `GET /view/sidebar`; the TS sidebar reads it through `state-card.ts`.
- `crates/ob-gui`, `ob-gui-views`: the window's cards, top panel, requests, stats and turns panes over the same models. `docs/gui/parity.json` marks the sidebar `partial` and blocking: expanded cards, the new-item prompt and the live feed are missing, and the default flips only when every blocking row is done. tmux stays supported and tested.
- `crates/ob-work/src/tty` (raw mode, input decoding, styles) and `viewer/` (`overbridge diff pane|viewer`): the pattern for a ported pane, pure renderers replayed from goldens recorded from TypeScript, a session over a `Term` trait.
- `order.rs` and `next.rs` of `ob-life` already are the sidebar's tab order and `a` key; `ob-watch` and `obd` own the watch tick and the sweep when the server is up.

What the sidebar process still does besides drawing, and so what a port must carry or hand over: the merged-PR sweep turn (`sweep-trigger`), the watch turn when `obd` is down, the CPU priority pass fallback, the auto-reaper, decorator runs (a sidebar starts them, because the input is its cards), the stage tracker, keeping the agent and orchestration panes alive, and key bindings.

## Options

**A. Keep the Bun renderers on purpose as the tmux UI.**
Cost: nothing now. Bun stays a runtime dependency of every terminal pane for as long as tmux is supported; `OVERBRIDGE_TS`-style fallbacks and the TS test suite stay. Each model change is made twice (`ob-view` and `src/state-card.ts`/`src/sidebar.ts`), and the drift guard is only the card JSON.
Parity risk: none.

**B. Port `sidebar` to Rust over the `ob-view` models, delete the TS.**
Cost: about 5,500 lines of TS to port plus 1,900 of tests; about 10 small layers (below). The pure parts (lanes, sort, heights, scroll, card lines, footer, help, key step) are large but mechanical and replay from goldens. The risk lives in the I/O: the poll loop, the duties above and the tmux interplay (focus, `ensureAgentPane`).
Parity risk: medium. The screen is bytes, so goldens recorded from TS (`renderSidebar` over fixture models, one per width, lane and footer state) pin it exactly; the loop and duties get e2e tests over a private tmux server, as `ob-life` does. Unported inputs (a model field the Rust `gather` does not read) are the realistic regression, so each layer reads only what its goldens cover and the rest stays TS until its layer lands.

**C. Wait for the GUI to be the default, then delete the sidebar.**
Not chosen: the cutover keeps tmux supported with no date, and the GUI sidebar row is still blocking.

## What GUI mode replaces

The window replaces the rendering and the keys, not the sidebar's duties: sweep, watch fallback, reaper and decorators still need a process, and `up` falls back to tmux wherever the window cannot open (SSH, headless, `up --fresh`). So the GUI shrinks who uses the tmux sidebar but not what it must do while tmux is supported.

## Recommendation: B, in layers, sidebar only

Port `sidebar` first. It is the pane that holds the duties and the shared model, and it is the one the GUI cards already track. `top`, `history` and `check-queue` follow as their own stacks once the sidebar port has put the shared terminal code (`term`, `pane-paint`) in Rust; `focused-diff` belongs to the diff family. Reasons: the models are already Rust, the key tables and tab order are already Rust, the tty layer exists, and keeping A means Bun stays on the hot path of every tmux session for the life of the tmux UI.

Layers, each green on its own, goldens recorded from the TS `HEAD` of main before the layer lands:

1. This record.
2. `ob-sidebar` crate, pure, depending on `ob-proto` and `ob-view` (the card models; it adds none of its own): `Entry`, lanes, sort and grouping, heights, scroll (`laneOf`, `sortEntries`, `entryHeights`, `scrollFor`). The pane loop lives in `ob-work` beside the diff pane, which owns the tty.
3. Card text: `stateText`, `durationText`, `wrapText`, `badgedRow`, `entryLines`.
4. Frame: `renderSidebar`, footer, help panel, borders, on the styling and width helpers `ob-work`'s `tty` and `viewer/term.rs` already hold; what `src/term.ts` and `src/pane-paint.ts` still have that those lack (frame budget, the painter that writes only a changed frame) is added there in this layer.
5. Input: `stepFor`, `targetFor`, `entryAt`, prompt, kill and start plans.
6. Gather: readers over `ob-view` and the cache files, the reaper and the stage tracker.
7. Duties: sweep, watch fallback, priority pass, decorator runs, keep-alive of panes.
8. The pane loop and `overbridge sidebar` routed to Rust, TS still the fallback.
9. Delete: the `sidebar` arm in `src/main.ts`, `src/sidebar*.ts`, the helpers no other pane uses, their tests, help text and the fallback.

Shared files (`src/main.ts`, `arch/arch.toml`, `docs/architecture.md`, routing tables) are touched in tiny layers of their own, rebased often.

## Not decided here

Whether `top`, `history` and `check-queue` are ported or left to the GUI; that waits for layer 8 to show what the shared terminal code costs.
