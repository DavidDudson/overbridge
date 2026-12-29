---
paths:
  - "crates/ob-pty/**"
  - "crates/obd/src/mux_run.rs"
---

- Keep `ob-pty` toolkit-free and in layer 3 above `ob-config`. The host stays dumb: the caller builds the `Spawn`.
- Never write agent state here. It stays hook-driven.
- Test the host over the scripted fake `PtyBackend`, not a real process, except in `tests/native.rs`.
- `attach` returns the replay and the event channel under one lock. Keep it that way so no output is missed.
- A client more than 256 chunks behind is dropped and reattaches. A client leaving never touches its session.
- `Host::busy` is what obd's idle exit consults. Keep every running session visible to it.
- After the scrollback ring wraps, enter the alternate screen ahead of the replay when the replay starts on it, and follow the replay with the bytes that restore the DEC private modes and the kitty keyboard stack (`modes.rs`). Extend `Modes` when a mode a client must mirror is added.
- obd is the one PTY host: it serves `ob_pty::daemon` on `<meta>/session.sock` over its own `Host`. There is no `ptyd` binary and no second lock.
- The host does not supervise. Restart policy stays with the caller.
- Start a session's terminal through `Backend::spawn_named` so a holder-backed backend can keep it under the session's id. A holder leaves only after its child exited and an owner heard the exit (or `LINGER`). A holder's files are named per start, so one that is leaving never removes its replacement's.
- A holder connection that ends without an exit frame says nothing about the child: redial, and report an exit of unknown cause only when the holder no longer answers. Never start a second holder for a child that may run.
- A holder that misses its start timeout is killed (`Stop`), not only stripped of its files.
- A holder dropping its owner closes only its write side, so input and sizes already on the way are still read. A redial never waits for a write to the old connection.
- A redialled replay goes through `quiet` (no queries, bells, notifications or clipboard writes again) and reaches clients as one chunk. Extend `quiet.rs` when a terminal answers or acts on a new sequence.
- The agent's session is `ob_pty::agent_id(ws)` (`agent-<ws>`).
- Input and size reach the child only from the client holding control (`Session::claim`/`release`, attach `mode: control`, `take` to take over). A client that names none writes only while nobody holds control.
- Read the scrollback size from `pty.scrollback-kib` of the root `config.yml`.

