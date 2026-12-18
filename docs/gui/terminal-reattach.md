# Reattach and scrollback memory (#615)

Decision for the GUI terminal panes: **`ptyd` and `obd` keep a byte ring, not a parsed grid, and restore terminal modes with a short tail after the replay.** The GUI parses the replay into an `alacritty_terminal` `Term` only for the terminal that is visible.

## Why not a parsed grid in the daemon

A `Term` costs 48 MB at 10,000 lines by 200 columns (measured in the #590 spike). Seventeen sessions would hold 816 MB in the daemon against a 60 MB budget for `ptyd` in the epic. The byte ring costs what its cap says.

## What a byte ring loses, and the fix

Replay of a wrapped ring drops the sequences that switched on bracketed paste, mouse reporting, focus reporting and the kitty keyboard protocol, so a reattaching client typed into the wrong mode. `ob_pty::Modes` follows those switches as the output passes through the pump and, when the ring has wrapped, an attach appends the bytes that set every tracked mode to its current state (absolute `h`/`l`, and the kitty stack as pop-all, base, pushes). Replaying the ring and then the tail leaves a client in the state the child last set, whatever the ring dropped. A ring that has not wrapped is replayed unchanged.

Not tracked: the alternate screen (the Claude TUI draws inline), colours, tab stops, character sets. A screen that depends on them redraws on the next resize; the GUI sends one on attach.

## Numbers (release build, this machine, other workspaces' checks running)

| Metric | Result | Budget |
| --- | --- | --- |
| Host RSS, 17 idle sessions | 3.6 MB total, 86 KB per session over a 2.2 MB base (256 KiB ring, empty) | ptyd under 60 MB |
| Idle CPU, 17 sessions, 10 s | 0 ticks | under 0.2 % |
| Mode tracker throughput | about 315 MB/s on busy colour-and-cursor output | an `alacritty_terminal` parse is about 160 MB/s, and a PTY delivers far less |
| Ring at the default cap (`pty.scrollback-kib` = 1024) | at most 1 MiB per session, 25 MiB for 25 sessions, only when full | ptyd under 60 MB for 17 sessions |

The default cap already fits the budget with room, so it stays. Run `cargo run --release -p ob-pty --example bench -- 17`.

## Open questions this settles

- Who restarts a crashed Claude while the GUI is closed: **obd** (`ob_pty::policy` and its supervisor, already merged). `ptyd` does not supervise.
- Wire protocol: unchanged and already documented in the `ob-pty` entry of [docs/architecture.md](../architecture.md): one JSON line per control call, binary frames `tag u8 | len u32 | payload` for output and exit.

## Not covered yet

An inline Claude redraw replayed from a ring cut mid-frame can show one torn frame until the next redraw. The client-side check against a real `claude` session comes with the session client layer of the terminal stack.
