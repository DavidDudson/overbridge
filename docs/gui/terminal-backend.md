# Terminal backend decision (#595)

Decision: **`alacritty_terminal` 0.26 for the parser and grid, drawn by our own GPUI element (`ob-terminal-gpui`), over `ptyd` sessions.** Closes the backend choice of [#595 spike(gui): terminal pane for shell and claude TUI escape hatch](https://github.com/DavidDudson/overbridge/issues/595); the build is [#1060 feat(gui): terminal pane on alacritty_terminal](https://github.com/DavidDudson/overbridge/issues/1060).

## Why this backend

- `gpui-terminal` and `boltz-terminal` target gpui 0.2; nothing off the shelf matches gpui 0.3 ([spike](../spikes/gui-mode.md)). Zed's `terminal` and `terminal_view` are GPL-3.0-or-later and not on crates.io.
- `alacritty_terminal` adds about 8 crates. The element on top of it is ours and is on main: [docs/architecture.md](../architecture.md) entries `crates/ob-terminal` and `crates/ob-terminal-gpui`.
- `libghostty-vt` via `gpui-cn` was not built. It would add a native toolchain to the Nix build and the crate budget for no gap we have measured; revisit only if the checks below fail.
- Agent sessions are owned by `ptyd`/`obd`, so they survive the GUI closing and the panes need no tmux ([terminal-reattach.md](terminal-reattach.md)). The GUI parses only the visible terminal.

## Numbers

`cargo run --release -p ob-terminal --example bench` (200x50 screen, 10,000 scrollback lines, 50,000 coloured lines), this machine, other checks running:

| Metric | Result | Budget |
| --- | --- | --- |
| Create a `Screen` | 0.18 ms | |
| Feed throughput | 106 MiB/s | a PTY delivers far less |
| Snapshot p50 | 0.229 ms | 16.7 ms frame |
| RSS, blank / full scrollback | 29.2 MiB / 75.5 MiB, 28.6 MiB before | one `Screen`, visible pane only |
| Write to next frame (spike, divs) | 2.5 to 7 ms, 6 samples | key-to-paint p99 under 8 ms |

Input fidelity (kitty keyboard, mouse reporting, bracketed paste, OSC 52, IME, selection, scrollback, synchronized updates) is covered by the unit tests of the two crates.

## Not measured

- Key-to-paint latency in the real window against Ghostty (a typometer run needs a display and a Ghostty install; synthetic key injection did not reach the window in the spike).
- A day of real use with a shell and a `claude` session.

Both stay open on [#1060](https://github.com/DavidDudson/overbridge/issues/1060). A result over budget reopens the `libghostty-vt` question.
