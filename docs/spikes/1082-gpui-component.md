# gpui-component for the GUI: adopt or reject

Spike for [#1082 spike(gui): evaluate gpui-component (Diff, tables, dock, theme) for the GUI](https://github.com/DavidDudson/overbridge/issues/1082), under the GUI epic [#590](https://github.com/DavidDudson/overbridge/issues/590).
Measured 2026-12-18 on Linux (Wayland, Hyprland, NVIDIA over Vulkan, 1280x760 window, 60 Hz), release profile of the repo.
Harness: [1082-gpui-component/](1082-gpui-component/) (own workspace, not a member of ours; `kit` feeds a patch to `gpui_component::diff::Diff` and scrolls it).

**Decision: reject as a dependency.** Keep GPUI with our own renderers behind `ob_gui_api::Pane`. The Diff widget misses the frame budget on a large patch, owns a row model we cannot attach review state to, and the crate adds 44 crates and a weekly breaking release stream. Revisit `Table` and `Resizable` only if a pane needs one and writing it costs more than a pinned copy of that module.

## Numbers

Input: `git diff -U3 HEAD~40` on main (410 files, 47,838 patch lines, 42,514 modified-side source lines), `gpui-component 1.0.0` on `gpui 0.3.0`, default features. Scroll: `scroll_to_line` 6 lines a frame for 6 s, frame interval from consecutive renders. CPU is user plus system time over the scroll divided by frames.

| Metric | Unified | Split | Our budget |
| --- | --- | --- | --- |
| Parse (`DiffFile::parse`) | 18.3 ms | 16.3 ms | ob-diffview parses a 96k-row diff in 13 ms |
| `DiffState::new` | 21.3 ms | 7.2 ms | n/a |
| First frame, from `main()` | 1498 ms (first run, cold) | 250 ms | 150 ms for an empty window; 165 ms for the kit with a worklist |
| Scroll frame p50 | 16.75 ms | 16.66 ms | 16.7 ms (vsync) |
| Scroll frame p99 | 33.8 ms | 21.0 ms | under 16.7 ms |
| Worst frame | 128 ms | 46.7 ms | n/a |
| Frames over 16.8 ms | 156 of 339 | 103 of 359 | none |
| CPU per frame while scrolling | 5.7 ms | 4.9 ms | n/a |
| PSS after the run | 173.5 MB | 186.5 MB | 150 MB for the whole GUI |
| Release binary | 29 MB (this harness) | | 24.6 MB for plain GPUI (spike) |

Our model in `ob-gui-diff` builds state for 96,400 rows in 2.8 ms, toggles split and unified in 0.85 ms and a cold viewport of 60 rows costs 0.01 ms (`cargo run --release -p ob-gui-diff --example bench`); the hand-rolled `uniform_list` diff of the GPUI spike held 16.7 ms p50. The rows are not the same size of patch, so read the comparison as "ours has headroom, the widget has none", not as a ratio.

Not measured, and said so: the hand-rolled diff re-run on the same patch (the number above is the spike's), selection and copy timing (the widget's selection is mouse-driven and `selected_text` needs a local selection, which a headless drive cannot make), `Table`, `List`, `Dock` and `Resizable` frame times, and macOS.

## Why reject

- **Frame budget.** p99 is twice the frame on a 48k-line patch in unified mode and the worst frame is 128 ms. `DiffState` keeps its rows in a variable-height `ListState` (measure then lay out) where our model has fixed-height rows in a `uniform_list`.
- **The model is theirs.** `DiffState` holds `Rc<Vec<DisplayRow>>`, the fold state, the selection and the syntax presentation privately. What we need on top (review comments that survive a re-parse, per-hunk stage and revert patches, gutter bars and the minimap, local-review chunks and risk marks, step-through by hunk) all lives in `ob-gui-diff` over `ob-diffview` rows. Using the widget means mapping every one of those onto its `DiffLinePosition` API and giving up the minimap, or running two models.
- **Memory.** PSS 173 to 187 MB with only a diff on screen, over the 150 MB budget for the whole GUI.
- **Cost.** A lockfile of 641 crates against 798 for our workspace shows 44 crates we do not already have: `notify`/`inotify`/`kqueue`, `lsp-types`, `html5ever` and `markup5ever` (markdown), `ropey`, `rust-i18n`, `globset`/`ignore`, `string_cache` and macro crates. They fall outside the `[gui]` crate budget in `arch/budget.toml` and `deny.gui.toml` would need new allowances.
- **Churn.** 1.0.0 landed on 2026-12-14 after 0.5.1 on 2026-02-05 and fourteen releases from 0.6.0 (2026-09-03) to 0.13.0, one a week, each a new minor of a 0.x crate (one yanked). Pinning `=1.0.0` with `gpui =0.3.0` is possible but every GPUI bump then waits on them.
- **Terminal.** No terminal element: it has no PTY or VT code. We keep the `alacritty_terminal` view in `ob-terminal-gpui` either way, so nothing is gained there.
- **Features.** Tree-sitter grammars and `syntect` are optional features and are off by default, so they are not the cost. `notify`, `lsp-types` and the markdown stack come in with the default feature set and cannot be turned off (there is no feature for them).

## What it does well

Worth knowing if the answer changes: a working Darcula theme from JSON (`ThemeSet`), `Tag` chips, an `init` that wires actions and keybinding contexts, word-level inline emphasis, conflict resolution views and sticky file headers in the Diff, and `Dock`, `Table` and `Resizable` modules with delegates. None of it is needed for the panes we have designed: layout is `ob_gui_api::layout`, theme tokens are `ob_gui_api::theme` with `OB_GUI_THEME`, and the worklist is a `uniform_list` over `ob_gui_views::worklist` rows.

## What follows

- #610 (local review pane) builds on `ob-gui-diff` and our renderer; no `gpui-component` types appear in a crate other than a future renderer.
- No change to `ob-gui`'s dependencies, `arch/budget.toml` or `deny.gui.toml`.
- Re-open if a release closes the p99 gap on this harness (`OB_PATCH=<patch> OB_MODE=unified|split kit`) and exposes its row model.
