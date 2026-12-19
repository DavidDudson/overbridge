---
paths:
  - "crates/ob-browser/**"
  - "crates/ob-work/src/browser/**"
---

- Keep `ob-browser` toolkit-free: no process, clock or GUI dependency besides `serde_json`, `thiserror`, `rustix` and `ob-fs`. Test lifecycle with fakes (`Process`, `Surface`, `Runner`, `Machine`).
- Reject unknown `browser` config keys and name the bad key. Default `mode` stays manual so an agent-started app cannot steal the diff; default `profile` stays workspace.
- A hidden browser must not be re-shown by `AppReady` (a dev-server restart must not undo the user's hide).
- Never emit `--no-sandbox` or `--remote-debugging-port`. Use `--remote-debugging-pipe` only for `Cdp::Pipe`. A test pins this.
- `profile_dir` refuses any name outside letters, digits, `-`, `_`, `.`, so a workspace name cannot climb out of the profile root.
- Refuse a compositor class or workspace holding characters that could split a `;`-separated batch (Hyprland, sway). Pass argv as a list for `Xdotool`, never a shell string.
- Set a short `TMPDIR` (`BROWSER_TMPDIR`) for Chromium: a long nix-shell one aborts it with "Socket path too long".
- A compositor adapter reports an error when the program exits 0 but says no. Pin its argv in tests; no adapter has run against a live compositor.
- `normalize_url` refuses `javascript:`, `data:`, `file:`, every other scheme, whitespace and bare words.
- A CDP decoder skips a bad or oversized (`MAX_MESSAGE_BYTES`) message and keeps decoding the next.
- Screencast streams only while the pane is visible and focused. Acks are paced to the rate cap.
- Do not add `browser open|close|status` to `proto/native-tools.json`: an agent must not take the user's diff slot.
- Keep `just browser-bench` within the epic budgets (`--check`).
