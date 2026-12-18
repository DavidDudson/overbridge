# Cutover: making the GUI the default

tmux stays supported and tested. `[gui] default = true` in repos.toml makes a bare `overbridge up` open the window instead of tmux (it also needs `[gui] enabled = true` and `ob-gui` on PATH; otherwise `up` says why and starts tmux). `up --fresh` and `up <name>` inside tmux always use tmux.

The built-in default, `BUILTIN_GUI_DEFAULT` in `crates/ob-life/src/up.rs`, flips to true only when `just gui-parity` passes: every row below that blocks the default is done. A test fails if it is true while one is open. CI runs `just gui-parity` as the informational job `gui / parity` (not in `ci-ok`, red while a blocking row is open) on pull requests that touch `docs/gui/`, the checker or `crates/ob-gui*`.

## Parity with tmux

<!-- parity-table -->
| Surface | Status | Blocks the default | Note |
|---|---|---|---|
| Workspace list, selection and tabs | partial | yes | The window lists workspaces, moves the selection and opens tabs; expanded cards, the new-item prompt and the live feed are missing. |
| Agent terminal of each workspace | missing | yes | No terminal pane crate is on main, so the window cannot host an agent session. |
| Top panel: lineage, PRs and buttons | partial | yes | Configured buttons reach the palette; the lineage and PR rows are not drawn. |
| Worklist | missing | yes | ob-gui-views has the models; nothing is mounted in the window. |
| PRs and reviews tables | missing | yes | ob-gui-views has the models; nothing is mounted in the window. |
| Diff panel | missing | yes | ob-gui-diff exists; it is not mounted in the window. |
| One key table for every list | done | yes | Parity with src/keys.ts is tested. |
| Darcula theme and terminal palette | done | yes | Tokens, contrast floors and a user overlay are tested. |
| Startup, idle CPU and memory gate in CI | done | yes | gui-bench compares head and base on every change. |
| Checks queue and recent runs | missing | no | Not mounted. |
| Perf and stats tabs | missing | no | Not mounted. |
| Requests and local review | missing | no | Not mounted. |
| Browser pane | missing | no | ob-browser exists; it is not mounted in the window. |
<!-- /parity-table -->

The table is generated from [parity.json](parity.json); a test fails when the two differ.

## Checklist

- [x] Startup, idle CPU and memory gated in CI against the base
- [x] One key table for every list, tested against `src/keys.ts`
- [x] Darcula theme and the terminal palette
- [x] `[gui] default` key and the `overbridge up` path behind it
- [ ] Terminal pane hosting the agent session
- [ ] Sidebar cards, top panel, worklist, PRs and reviews and the diff panel mounted in the window
- [ ] `just gui-parity` green, then `BUILTIN_GUI_DEFAULT = true`

The two-week trial that was planned is dropped: the default flips as soon as the table is green.
