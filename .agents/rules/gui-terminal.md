---
paths:
  - "crates/ob-terminal/**"
  - "crates/ob-terminal-gpui/**"
  - "crates/ob-gui/src/terminals.rs"
  - "crates/ob-gui/src/agent_attach.rs"
---

- Drive the terminal through obd's session host on `session.sock`: `agent-<ws>` for Claude, `gui-<ws>-<kind>` for the rest, so a restarted GUI reattaches. The agent pane attaches to `agent-<ws>` and never starts one. A dead workspace agent pane gives way once `agent-<ws>` runs again (`Terminals::replace_agent`), checked off the window thread on sidebar and agent reads; only opening it again retries a failed attach. A GUI attaches as a viewer unless it claims control. Never type Enter for the user into the shell pane.
- Keep the `ob-terminal` frame decoder tolerant: skip unknown tags, reject lengths over `max_payload`. Raise `ClientConfig.max_frame_bytes` together with `pty.scrollback-kib`.
- Copy a terminal selection to the clipboard and primary selection on release or Ctrl-Shift-C (also Cmd-C on macOS, with Cmd-V to paste), never an empty one. Confirm every copy, OSC 52 too, with the hint inside `TerminalView`, never a notice.
- Open a terminal link (OSC 8 or a written URL, `ob-terminal`'s `links.rs`) only when its scheme is http or https. Ctrl, Super or Shift with a left click opens it even when the program reads the mouse; a plain click stays the program's.
- Keep `Notice::Clipboard` copy-only: a program must never read the clipboard.
