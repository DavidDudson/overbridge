# The native GUI

`overbridge gui` opens a native window (`ob-gui`, built on GPUI) beside the tmux interface. tmux stays the default; the GUI is off until you turn it on. [cutover.md](cutover.md) says when that changes.

## Turn it on

```toml
# repos.toml
[gui]
enabled = true                # false (default): overbridge gui refuses to open the window
default = false               # true: a bare overbridge up opens the window instead of tmux
theme = "~/gui-theme.json"    # optional: token colours laid over Darcula
```

`overbridge gui` runs `ob-gui` from `PATH`, or the binary named by `OVERBRIDGE_GUI_BIN`. Build it with `cargo build --release -p ob-gui`, or `nix build .#gui` on Linux. The GUI crates sit outside the core workspace gates; their own recipes are `just gui-clippy`, `just gui-test` and `just gui-deny`.

## What the window does today

- Draws the workspace list: one row per workspace with its activity dot, claimed repos, PR and check result, iceboxed and blocked marks. `OB_GUI_SIDEBAR` names a saved `GET /gui/sidebar` body until the window reads the server itself.
- Keys, from the same table as the terminal panes (`src/keys.ts`; a test fails when the two differ): `j`/`k` or the arrows move, `g`/`G` jump to the ends, `enter` opens the workspace as a tab, `q` or `ctrl-c` quits.
- `ctrl-k` opens the command palette. Type to narrow it (letters in order, any case), `up`/`down` highlight, `enter` runs, `escape` closes. Configured top-panel buttons appear as `Button: <text>` when `OB_GUI_TOP` names a saved `GET /gui/top/<ws>` body.

## Theme

The window is Darcula. A theme file is a JSON object of token names to `#rrggbb` colours, laid over it:

```json
{"background": "#101010", "ansi_1": "#ff5555"}
```

Token names are the `snake_case` names of `Token` in `crates/ob-gui-api/src/theme.rs` (`foreground`, `panel`, `selection`, `success`, `diff_added_background`, `syntax_keyword`, `terminal_cursor`, `ansi_0` to `ansi_15`, and so on). One bad entry refuses the whole file: the reason goes to stderr and the window uses Darcula.

## Environment variables

| Variable | Effect |
|---|---|
| `OB_GUI_THEME` | Theme file; `overbridge gui` sets it from `[gui] theme` |
| `OB_GUI_SIDEBAR`, `OB_GUI_TOP` | Saved sidebar and top-panel bodies the window reads |
| `OB_GUI_BENCH` | Print `theme_load_ms`, `palette_open_ms` and `first_frame_ms` on stderr |
| `OB_GUI_EXIT` | Quit after the first frame |
| `OB_GUI_IDLE_SECONDS` | Hold the window this many seconds after a 3 s settle, then print `idle_renders` and `build_p95_us` on stderr and quit |

Flags are on for any value but unset, empty or `0`.

## Performance budget

Every GUI change is checked in CI against its base (informational, not a merge gate): startup (first frame), idle CPU over 60 s, memory, idle renders over the 60 s (a count, also capped at 30) and the p95 of building a frame's element tree (layout and paint are not in it), each allowed the larger of a relative share, a unit floor and the base's own spread. Run it locally with `just gui-bench`. Measured on the release build: first frame about 160 to 260 ms with 200 workspace rows, theme load 0.01 ms, palette open 0.004 ms.
