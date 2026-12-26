---
paths:
  - "crates/ob-checkq/**"
  - "crates/ob-check/**"
  - "crates/ob-checks/**"
  - "crates/ob-config/src/root/machine.rs"
  - "crates/obd/src/reclaim*.rs"
  - "crates/ob-meter/**"
  - "crates/ob-job/**"
  - "crates/ob-cli/src/refresh.rs"
  - "crates/ob/tests/job_rows.rs"
  - "crates/obd/src/priority_run.rs"
  - "crates/obd/src/reap_run.rs"
  - "crates/ob-proc/**"
  - "crates/ob-config/src/root/limits.rs"
---

- Read `timeout-seconds`, `timeout-rules`, `heavy-timeout-seconds`, `timeout-headroom`, `max-timeout-seconds`, `check-scope` and `priority-classes` only from the root config. A `--timeout-seconds` flag may only lower the limit.
- Add every new scope refusal to `scopeRefusal` (`crates/ob-checkq/src/scope.rs`), never to `check()`, so a checked-out branch cannot loosen it.
- Add a new command wrapper (`direnv exec`, `nix develop -c` and the like) to `wrapped_command` in `crates/ob-shellview/src/invocations.rs`; never unwrap `overbridge check`.
- Refuse `sh -c` scripts that chain commands (`chain_refusal`, `crates/ob-checkq/src/command.rs`).
- Look up ticket owners in one batch per poll, never one `ps` per ticket.
- Keep the check queue lock-free: one ticket file per check in `<meta>/check-queue/`. Keep the ticket format compatible with tickets an earlier build wrote.
- Count every running ticket, not only those ahead, in the `gateFor` caps.
- Gate heavy checks on `MemAvailable` less the recorded peak, never on swap in use or memory PSI alone. Never hold a check with no recorded peak, or the first run of an idle queue.
- Measure a check only from its own cgroup scope (`crates/ob-checkq/src/cgroup.rs`); where the probe fails, run the command unwrapped and record no usage.
- Treat only exit 0 as a recorded run time for `skip-queue-seconds`.
- Add a heavy program to `HEAVY_PROGRAMS` in `crates/ob-check/src/flow_heavy.rs` and `crates/obd/src/reclaim.rs`.
- Write a check-command command key only after `record::redact_command` redacts it.
- Key a reuse of a check on the worktree tree, or on `check-inputs` globs (`inputs:` prefix; no match means no reuse).
- Record a check answered from the pass or failure store as `check-reuse`; a `check` record is a command that ran.
- In this repo's `check-inputs`, only exclude a path the gate cannot read, and pin it in `crates/ob/tests/repo_guards.rs`.
- A detached holder keeps its place past `wait-seconds` and settles its wake on every exit but a signal (which the wake reports lost).
- Deliver no wake result while there is no session, and count a finished but undelivered result as work that keeps the workspace.
- Hold a wake result back only for a turn in progress. A live background shell is not one: deliver to that agent, and never icebox it.
- Test queue logic as pure functions; `crates/ob-check/tests` drive the real queue.
- Never weaken `crates/ob-checks/tests/golden`: they are frozen from the TypeScript output that is gone.

- Renice only build trees, never a workspace (a non-root user cannot lower a nice again).
- Stop a check's wrapper together with the check so its stall timer does not kill it.
- Start a detached `sh` that sends SIGCONT after the cap whenever you stop a process, so nothing stays stopped.
- Record each pressure step as a `reclaim` history record with `action`.
- Keep `config.schema.json` and the README in step with `MACHINE_KEYS`.

- Add a new periodic child command to `ob_cli::refresh::job_of`.
- Call `markJobFailed()`/`ob_meter::mark_failed()` where a job exits 0 but keeps cached rows after an error.
- Keep `ob-meter` at layer 1 (rustix only) and `ob-job` at layer 2.
- Tag Rust job rows `impl: "rust"`.
- Cover a new job row in `crates/ob/tests/job_rows.rs`.

- Read process data only through `crates/ob-proc` (`/proc` on Linux, `ps` on macOS); never read `/proc` directly.
- Attribute a process to the workspace whose `OVERBRIDGE_NAME` it set, not an inherited one. Never touch the multiplexer, its ancestors or the server.
- Leave a workspace with no class in its top cache without a target.
- Treat unreadable state as "leave orphans alone" in `reap`. Move a gone workspace's folder aside only when it holds no workspace, and stop its processes first.
- Keep `ob-proc` free of `unsafe`; ask `/proc` or `ps` for liveness instead of signalling.
- Compare `ob-proc` output against the frozen `crates/ob-proc/tests/fixtures/golden.json` and edit that file only on purpose.

- Run every periodic child, `gh` and `git` call through `bounded`/`watchdog`/`timeoutMs(kind)`.
- Never add a spawn without a `timeout`, `bounded` or `watchdog` nearby; keep interactive and detached launchers the only exceptions.
- Keep `config.schema.json` and the README's Time limits paragraph in step with `TIMEOUT_KEYS`.
