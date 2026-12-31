---
paths:
  - "crates/ob-machine/**"
  - "crates/obd-cmd/**"
  - "crates/obd/src/{ticker,watch_*,wake_*}.rs"
  - "crates/obd/src/wake_run/**"
  - "proto/fixtures/{webhook,reap,priority,reclaim,watch}/**"
---

- Keep the machine passes and the reaper in `ob-machine`, which never depends on `obd`: it reads what the daemon holds through a port (`tops::TopData`).
- Own a tick pass only through `obd serve --own-pass <name>` (`SUPPORTED` in `ticker.rs`). Keep pass order usage, reap, reclaim, priority, tracker; a failed pass must not stop the next.
- Own the watch tick only through `obd serve --watch-arg`. Take the single flight on `State.watch_pid` so two ticks never run; release it when the tick ends.
- Reap: leave every process alone when the state is not a mapping. Count an unreadable workspace folder as held. Write `reap-pending.json` and `reap.log` as its readers expect.
- Reclaim: store the state before running any step; continue stopped pids before killing a tree (TERM, grace, KILL); a dry run touches nothing. A browser panel (command line holds `--class=overbridge-browser-`) is killed whole before any other victim and is never stopped or reniced. On exit continue every recorded sleeper (`Ticker::retire`).
- Keep the restart state of pressure (counters, sleepers, paused) and CPU priority (background pids) in `reclaim.json`, under `pressure` and `background`; write it only through `patch_doc` (`pressure_state.rs`).
- Ask for no user question in the notice for a stopped process: it resumes by itself. For a killed process that is neither a check nor a build tool, have the agent report it in its reply and ask only when it cannot go on.
- Keep `proto/fixtures/{webhook,reap,priority,reclaim,watch}/cases.json` the source of truth, edited by hand with the Rust rule; the `*_golden.rs` tests in `crates/ob-machine/tests` (reap, priority, reclaim) and `crates/obd/tests` (webhook) replay them.
