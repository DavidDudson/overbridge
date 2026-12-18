# Spike: the smallest LSP slice

Branch `task/lsp-system-spike`, draft PR, everything off by default. Design: [../lsp-system.md](../lsp-system.md).

## What the slice contains

| Piece | Where | State |
| --- | --- | --- |
| `ob-lsp` core: Content-Length framing, readiness tracker, blocking stdio client with a deadline per request, diagnostics store | `crates/ob-lsp` | unit-tested, clippy clean |
| Probe that drives one real rust-analyzer and prints cold start, warm latency, edit-to-diagnostics latency, resident memory and idle CPU | `crates/ob-lsp/examples/lsp_probe.rs` | run, numbers below |
| Symbol-grep nudge for Bash searches on Rust and TypeScript, once per 10 minutes per workspace, with a fires and suppressed counter | `crates/ob-hook/src/lsp_nudge.rs`, wired in `run.rs` `bash_advice` | **off unless `OVERBRIDGE_LSP_NUDGE` is set** |
| obd-owned server, `/lsp/*` routes, native tools, post-edit diagnostics rule, `--by lsp` history view, root `lsp` config block | not in the spike | tickets below |

Why an environment variable and not the root config block: the root config parser lives in `crates/ob-config/src/root/mod.rs`,
which is over the 1000-line file ceiling and may only shrink, and it rejects unknown keys. The block needs that file split first.
Why no obd wiring: `obd` is at its fan-out ceiling (16 of 16), so the edge needs a reviewed ceiling change, which belongs in its own PR.

## Numbers

Machine: 28 cores, 62 GB, rust-analyzer nightly 2026-11-23, this repo (about 50 crates) at its worktree root, `checkOnSave` off,
other workspaces and checks running at the same time. Two runs of the same probe:

| Metric | Run 1 | Run 2 |
| --- | --- | --- |
| `initialize` answered | 4.9 ms | 2.5 ms |
| Spawn to "ready" (server reports idle and healthy) | **7.3 s** | **2.4 s** |
| `workspace/symbol` p50 / p95 (20 calls) | 15.2 / 22.7 ms | 11.9 / 14.8 ms |
| `textDocument/definition` p50 / p95 | 0.40 / 1.10 ms | 0.35 / 0.64 ms |
| `documentSymbol` on a 836-line file (110 symbols) | 4.8 ms | 4.6 ms |
| Edit (a type error appended) to first error published | not matched (probe match was too narrow) | **50 ms** |
| Resident memory after ready, server plus children | **1458 MiB** | **1451 MiB** |
| Resident memory after 15 s idle | 1458 MiB | 1451 MiB |
| CPU while idle (15 s window) | 0.0% | 0.2% |

Reading them:

- **Warm queries are not the problem**: single-digit to low-double-digit milliseconds. A tool call to a ready server costs less than the tool-call overhead around it.
- **Cold start is seconds, not minutes**, on a warm disk cache. Run 1 is the honest cold number for a machine that has not touched the project recently; it still said "ready" in 7 s. "Ready" here is the server's own idle report; the sources warn that a first answer can be partial even then, so the service must keep checking answers (a symbol list that is empty for a name that grep finds) before trusting it. Not yet measured: a first query immediately after ready.
- **Memory is the constraint**: about 1.45 GiB per rust-analyzer for this workspace, flat when idle. Twelve active workspaces at one server each would be about 17 GiB resident, which is why the design has `max-servers`, LRU idle reaping and a per-server cap rather than one server per workspace. The default of three servers is about 4.4 GiB.
- **Idle CPU is negligible**, so idle reaping is about memory, not CPU.
- **Edit to diagnostics is fast (50 ms) with `checkOnSave` off**, but rust-analyzer's own diagnostics are a subset: they come from its analysis, not from `cargo check`. In this very session the editor integration showed false type errors on files that compile (unsized-coercion and `!` on `bool` reports on code that `cargo clippy` accepts). So post-edit diagnostics must be labelled as the server's view, must never be the gate for "done" (`overbridge check` stays that), and need a false-positive count before they are shown by default.
- Built-in `LSP` tool in an agent session, same repo: first `workspaceSymbol` 117 ms **empty**, then correct (361 ms) after the index was ready. That is the cold-start hazard the readiness state exists for.

## Not measured, and why

- Memory per server in the TypeScript case: the TS server is not wired. The sources report about 0.7 to 0.9 GiB.
- Other workspaces' existing servers: `/proc` of other processes is refused in this sandbox.
- Concurrent load: the probe ran next to other checks, not under a controlled load.
- Effect on agent token use: needs the Stage 0 counters, not this spike.

## How to run the probe

`overbridge check overbridge -- cargo run -q -p ob-lsp --example lsp_probe -- rust-analyzer . <rust file> <symbol in it> [idle-seconds]`

## Proposed tickets (not created)

1. **Stage 0: symbol-grep and big-read nudges to the built-in LSP tool** (ob-hook only), a counter store, tests; promote the env switch to the root `lsp` block after item 2.
2. **Split `ob-config` root/mod.rs** below the file ceiling (prerequisite for any new root block); add the `lsp` block (`enabled`, `nudge`, `max-servers`, `idle-minutes`, `max-rss-mb`).
3. **obd LSP host**: `lsp_run.rs` and `lsp_route.rs`, `Core::set_lsp`, supervised rust-analyzer per worktree, readiness, idle reap, LRU and rss admission; raises the `obd` fan-out ceiling by one.
4. **Native tools** `lsp_definition`, `lsp_references`, `lsp_hover`, `lsp_symbols`, `lsp_diagnostics`, `lsp_rename_preview`, `lsp_status`: rows in both proto tables, regenerate the tools doc.
5. **Post-edit diagnostics rule** (PostToolUse Edit/Write, 300 ms bound, labelled as the server's view) plus file watching and `didChangeWatchedFiles` for shell edits and branch switches.
6. **`history --by lsp`** and the rule-level fires, follow-ups and false-positive records; the promotion fold with auto-demotion.
7. **TypeScript server** (syntax-only mode off, memory measured), then tsgo evaluation.
8. **Whole-file read rule**: outline first, then ranged read; refuse-once only after item 6's numbers.
9. **Worktree lifecycle**: per-worktree target dirs, cleanup on remove, icebox and reap paths.
