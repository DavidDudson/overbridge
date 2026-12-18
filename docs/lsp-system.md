# Decision record: an LSP system for overbridge

Status: proposed, 2026-12-18. Spike on branch `task/lsp-system-spike` (draft PR, everything off by default).
Inputs: [lsp-research-notes.md](lsp-research-notes.md). Scope: Rust (rust-analyzer) and TypeScript (typescript-language-server, tsgo later).

## 1. Problem and baseline

Hypothesis from the sources: agents search text where a language server is exact, read whole files where an
outline or hover would do, and edit without feedback until a slow check. The independent evidence is mixed
(grep is competitive for "find all usages"; diagnostics after edit and exact definition/hover are the sure wins),
so our own numbers decide what to build.

Measured with `overbridge history` over the last 168 h (window 2026-12-11 to 2026-12-18, all workspaces on this
machine, 696 sessions). Token figures are characters divided by 3.5 to 4, an estimate, not a meter reading.

| Signal | Value | How measured | Limit |
| --- | --- | --- | --- |
| Shell calls (Bash + REPL `$`) | 59.8k | `--by patterns` | patterns are normalised, literals replaced |
| Calls that are text search (rg, git grep, grep) | 19.1k (32%), 1.44 Ms of call time (about 24 min summed), 27.1 M chars out (about 7 M tokens) | `--by patterns` | includes non-symbol searches |
| Text search aimed at `.rs`/`.ts` | 6.3k calls, 8.8 M chars (about 2.4 M tokens) | same | upper bound for "symbol grep"; the normaliser hides whether the pattern is a symbol |
| Shell partial reads (`sed -n`, cat, head, tail) | 3.0k calls, 11.3 M chars | same | |
| Read tool calls | 44.9k (header count); 68.5k including calls made inside the REPL | `--by total`, `--by calls` | two counts differ by the REPL's inner calls |
| Reads with output over 12k chars (about 300+ lines, so almost certainly whole-file) | 18.7k calls = 27% of reads but **788 M of 975 M chars (81%)** | `--by calls`, `out` field | no offset/limit field recorded; size is the proxy |
| Edit + Write calls | 20.9k (header) | `--by total` | |
| LSP tool calls | **1** (my own, in this session) | `--by total` | agents ignore the tool |
| Dedicated Grep and Glob tool calls | 7 and 5 | `--by total` | agents search through the shell, so the hook must read shell commands, not just a Grep tool |

What the numbers say:

1. **Whole-file reads dominate cost, not grep.** Four fifths of read volume is large reads. This is the biggest lever and it is language-agnostic; an outline-first rule (documentSymbol, then a ranged read) is the LSP-shaped answer.
2. **Symbol grep is real but bounded**: at most 6.3k calls and 2.4 M tokens a week, much of it legitimate text search. The saving is some fraction of that, so the claimed 70-90% should be read as a ceiling on a minority of calls.
3. **Edits are unfed back**: 21k edits with no per-edit diagnostics. Edits are followed by `overbridge check` runs (queued, slow); the saving is shortening the loop for type errors, which we cannot size from history because "error found by a later check that a server would have shown" is not recorded. The spike adds that counter.
4. **Adoption is nil without prompting** (1 LSP call). A tool surface alone changes nothing; the nudge is required.

Not measured, and why: edits followed by a failing check on a type error (no such class in history), time lost
to wrong-file reads (no step linkage). Both need the counters in section 7.

Built-in LSP tool, measured live in this session on this repo (rust-analyzer on an unindexed worktree):
first `workspaceSymbol` 117 ms and **empty** ("not finished indexing"), `documentSymbol` 92 ms, then
`workspaceSymbol` 361 ms with correct results. That is the cold-start failure the sources describe: a fast, confident, empty answer.
Resident memory of the existing servers could not be read from this sandbox (`/proc` of other processes is refused); the spike measures its own child.

## 2. What exists and what constrains the design

- **Hooks.** `ob-hook` (layer 6) is one process per tool call. `guard --record` decides (via `ob-guard`, layer 2, fail closed, 20 s watchdog) and records. Advice flows out as `additionalContext`; Bash advice lives in `read_nudge.rs` (searches, `cat`/`head`/`sed -n` reads, a store at `<meta>/read-nudge/<ws>.json`), with off switches by environment variable and golden corpus parity (`proto/fixtures/nudge`). The Rust hook runs in about 1-3 ms, so a rule that needs a process or a socket call costs more than every other rule combined: **rules must stay pure and read a cached marker, and only call obd when they need an answer.**
- **Denials and history.** `overbridge history --by denials,hooks,blocked,patterns` already folds guard denials by rule id (`guard:<first six words>`), hook timing by hook, and shell patterns. New rules get their id for free; promotion decisions can read the same data.
- **Native tools.** `proto/native-tools.json` + `proto/mcp-tools.json`, served by `ob-mcp` (layer 3, fan-out ceiling 5); a new row needs the plugin skill table regenerated.
- **Daemon.** `obd` (layer 4) hosts passes (`ticker`, `pass`, `reap_run`, `usage_pass`), the PTY session host (`ob-pty`) and a unix-socket HTTP handler (`handler.rs`). `ob-pty` already solves "spawn a child, supervise it, restart with backoff, own its lifetime".
- **Arch ceilings that bite** (`arch/arch.toml`): `obd` fan-out is 16 and uses 16; `ob-hook` fan-out is 10 and uses 10; `ob-config`'s `root/mod.rs` is over the 1000-line file ceiling and may only shrink; `ob-mcp` has 5 of 5. So: LSP code goes in **a new crate**; `obd` raises its ceiling by one in the PR that adds the edge (a reviewed diff); `ob-hook` adds **no** dependency (it talks to obd through the existing `obd-client`); config parsing for the new block goes in its own module, not in `root/mod.rs`.
- **Claude Code's built-in LSP tool** (operations: goToDefinition, findReferences, hover, documentSymbol, workspaceSymbol, goToImplementation, prepareCallHierarchy, incomingCalls, outgoingCalls) is available in this session. It starts a server **inside each agent session**: per workspace, per agent, not shared, not reapable by us, with no readiness report and no diagnostics operation.
- Style rules: no allow attributes, no single-character names, no `unwrap` in non-test code, files under 1000 lines, public API counted (`pub-budget`).

## 3. Options considered

| | Option | For | Against |
| --- | --- | --- | --- |
| A | Prompt rule only (a line in CLAUDE.md) | zero code | the sources show it works about half the time; we have 1 LSP call a week with such rules present |
| B | Nudge hooks that point at the **built-in** LSP tool; no service | smallest; ob-hook only; measures adoption and read savings at once | server per agent session (memory times a dozen workspaces); no readiness; no diagnostics; cold start returns empty answers |
| C | **obd owns one server per (worktree, language)**; native tools through `ob-mcp`; hook rules and post-edit diagnostics read obd | bounded memory and CPU by policy, readiness reporting, shared across an agent's subagents, diagnostics on edit, metrics | most code; a new long-lived child process type in obd; dependence on server quality |
| D | Third-party LSP MCP server per session (cclsp, Serena) | exists today | same per-session cost as B, plus a dependency we do not control; no worktree policy |
| E | Separate daemon (`lspd`, like `ptyd`) | isolates a crash and memory from obd | two daemons to supervise; needs its own lock/socket; obd already has idle-exit and busy semantics |

**Decision: C, reached through B.** Build order:

1. **Stage 0 (B, a few days):** the nudges and counters for whole-file reads and symbol greps, pointing at the built-in tool where a server is configured. This proves adoption and measures saving with no service. If whole-file reads do not fall, C is not worth it.
2. **Stage 1 (the spike slice below):** the `ob-lsp` core and one obd-managed rust-analyzer behind a flag, with a probe that produces the numbers this record needs.
3. **Stage 2:** native tools and post-edit diagnostics. 4. **Stage 3:** TypeScript. 5. **Stage 4:** nudge to deny, by measurement.

E was rejected for now: obd already has the lock, the idle exit (`SessionHandle::busy`) and the supervisor pattern; revisit if the server's memory must be isolated from obd's own.

## 4. Design

### 4a. Service (obd, per repo-worktree and language)

- **Crate `ob-lsp` (layer 2, policy over a process port).** Pure parts: JSON-RPC framing (Content-Length), request ids, a response router, readiness state machine, supervisor policy (backoff, give-up), idle policy, admission policy. Port parts: spawn a server child and talk stdio; the `Spawn` trait takes a fake in tests, as `ob-pty` does. Dependencies: `serde_json`, `ob-proc`/`ob-spawn` only.
- **Key and lifecycle.** A server is keyed by `(worktree root, language)`. Root = the directory with `Cargo.toml` (workspace root) or the nearest `tsconfig.json`/`package.json`, found by walking up from the file the call names. Two worktrees of one repo get two servers (different roots, different target dirs); this is correct and is where memory goes (see 4d).
- **States:** `Cold` (not spawned) → `Starting` (initialize sent) → `Indexing` (progress notifications active) → `Ready` → `Idle` (no query for `idle-minutes`; reaped to `Cold`) → `Failed` (backoff; after N crashes in a window, stays `Failed` and callers get "unavailable", never a hang). **A query before `Ready` returns `not-ready` with the state and elapsed time, never a partial answer.** This is the single most important lesson of the sources.
- **Warm.** On first use per worktree, spawn and begin indexing in the background; the call that triggered it waits up to a bounded time (default 5 s), then answers `not-ready` and the agent falls back to its normal tools. A worktree just claimed by `overbridge checkout` may pre-warm only when admission allows.
- **Single flight.** One request pipeline per server; identical in-flight requests share one answer; `textDocument/didOpen` for a file once; the server is told about files the daemon sees change (see 4d).
- **Bounded resources (a dozen workspaces share the machine, 28 cores, 62 GB here; the box also builds).** Policy, all in the new root-only `lsp` block: `max-servers` (default 3 rust-analyzer-class), `max-rss-mb` per server (soft: restart with a smaller cache when exceeded), `idle-minutes` (default 10), `index-cpu-percent` gate through the existing pressure/priority machinery (`obd::pressure`, `priority_run`: indexing runs niced, and a cold start is refused while `check` jobs saturate the box). Eviction is least recently used among idle servers; a server with a live query is never evicted. rust-analyzer is told not to run `cargo check` on save (the `overbridge check` queue owns builds) and to use a separate target dir so it never contends with the checks' target lock.
- **Where it lives in obd:** a pass-style module `lsp_run.rs` (I/O) over a pure `lsp_route.rs` (HTTP `/lsp/*`), mirroring `session_route.rs`/`session_run.rs`; `Core::set_lsp` installs a handle. The idle exit consults `busy` for servers like it does for sessions. A server child is the daemon's, so an obd restart ends it and the next call re-warms (no state worth persisting).

### 4b. Tool surface (MCP / native tools)

Rows in `proto/native-tools.json` and `proto/mcp-tools.json`, served by `ob-mcp`, which forwards to obd over `obd-client`:

| Tool | Answers | Notes |
| --- | --- | --- |
| `lsp_definition` {path, symbol or line/col} | where defined | accepts a **name** and resolves through workspace symbols plus the file, so the agent never counts columns (the built-in tool needs 1-based line and column) |
| `lsp_references` | all uses | marks result as "server view; confirm with text search before delete or signature change" (string references, macros and cross-language uses are missed) |
| `lsp_hover` | type and docs | |
| `lsp_symbols` {path} or {query} | outline of a file, or workspace search | the replacement for whole-file reads: outline first, then a ranged read |
| `lsp_diagnostics` {path?} | errors and warnings now, with a freshness stamp | waits for diagnostics after the last edit up to a bound |
| `lsp_rename_preview` {symbol, new} | the edits a rename would make, **preview only** | never applies; the agent applies through Edit |
| `lsp_status` | state per server, rss, last used | for humans and `history` |

All answers carry `state` and `indexedAt`; none is partial without saying so. Output is capped (default 100 locations, with a count and a "more" marker) so a tool cannot reproduce the grep flood.

### 4c. Hook rules (ob-hook and ob-guard, nudge first)

Rules, all pure over the command text or tool input, switchable, and silent unless the server for that file type is **Ready or Warm-able** (read from a small marker file obd keeps, `<meta>/lsp/<ws>.json`, so the hook does no socket call on the fast path):

1. **symbol-grep** (Bash/REPL `rg`/`grep`/`git grep` and the Grep tool): the pattern, after stripping flags, is one identifier-shaped token (or a dotted/path-qualified one), the targets are Rust or TypeScript files or directories with them, and no listing flags (`-l`, `-c`, `--files`). Advice names `lsp_definition` / `lsp_references` and says the search still runs. Once per session per symbol class, then silent. Passes: mixed alternations, regexes with metacharacters, words in comments or docs, and config or lock files.
2. **whole-file read** (Read tool without range on a Rust/TS file over a line threshold, `cat` of one): advice "outline first": `lsp_symbols` then a ranged Read. Refuse-once is a later stage (4c-promotion).
3. **edit-then-diagnostics** (PostToolUse on Edit/Write of `.rs`/`.ts`): ask obd for diagnostics of that file with a short bound (300 ms); if errors exist, add them as context ("N errors in this file: ..."), else nothing. This is the one rule with a call to obd, so it is off the fast path and skipped when no server is Ready. It never blocks.
4. Records: every fire and every follow-up (did the next call use an LSP tool? did the next call repeat the read?) lands in history with the rule id.

**Escape hatches:** an environment switch per rule (`OVERBRIDGE_NO_LSP_NUDGE`), the root `lsp.nudge: false`, "the same call repeated passes" for any deny, and a path/pattern allow list in the root block. A deny never applies to a subagent or to a file with no ready server.

**Promotion nudge → refuse-once → deny** is by measurement per rule, computed from history (see 7), never by calendar:

| Step | Entry condition (rolling 7 days, at least 200 fires) |
| --- | --- |
| nudge → refuse-once | follow-up adoption under 30% (the agent ignores the advice) **and** false-positive rate under 5% **and** median tool latency under 400 ms **and** server Ready on over 95% of fires |
| refuse-once → deny | repeat-pass rate under 10% (agents mostly comply on the first refusal) **and** no rule-caused retry loops **and** the user signs off in the PR that flips it |
| any step → back | a false-positive rate over 10%, or the p95 delay over 1 s, demotes the rule one step automatically |

False positive = the agent repeated the identical call right after the nudge or refusal and the repeat found something the server answer would have missed (we record the repeat, and for symbol-grep whether the grep hit a non-code file). Hard blocks follow the kit's own lesson: a block costs a turn at full context.

### 4d. Worktrees

Each worktree is its own project root, with its own server and its own index; sharing a server across worktrees would answer from the wrong files. Consequences: (1) the root is resolved from the file path, not the agent's cwd, and checked to sit under a registered workspace; (2) `overbridge checkout` or branch change is a file-system event the server must hear about: obd sends `workspace/didChangeWatchedFiles` from a recursive watch on the roots it serves (the sources show shell-side edits are otherwise missed, and a branch switch rewrites hundreds of files); (3) when a workspace is removed, iceboxed or reaped, its servers go with it (the removal paths already skip iceboxed ones; the LSP pass joins that list, fail closed); (4) rust-analyzer target dirs: one per worktree under `<meta>/lsp/<ws>/target`, deleted with the workspace, and counted in the disk budget; (5) memory scales with active worktrees, hence `max-servers` and LRU eviction. Measured numbers in section 6 decide the default.

### 4e. Metrics (visible through `overbridge history`)

Additions, all recorded as data with no prompt or command text:

- **Hook rules**: fires, follow-ups, repeats, false positives per rule id (extends `--by denials` and `--by hooks`).
- **New view `--by lsp`**: per language: state time, cold start p50/p95, query latency p50/p95, not-ready answers, servers evicted, restarts, rss peak, queries by tool, and "reads avoided" (an outline call followed by a ranged read of that file versus a whole read).
- **Effect**: weekly whole-file read characters, symbol-grep calls, edits followed by a failed check on a type error, against the 168 h baseline in section 1. The seven-day baseline table is the control; we compare before and after on the same workspaces.

### 4f. Opt-in per workspace and hard bounds

A dozen workspaces must never start a swarm of memory-heavy servers, so every server is opt-in per workspace and bounded for the whole machine.

- **Default off, twice.** `lsp.enabled` is false, and even when it is true no workspace is served until it opts in; a global enable never starts anything for all workspaces. The flag is `workspaces.<ws>.lsp` in `state.json`. `overbridge lsp enable|disable [--ws <name>]` and the native tools `lsp_enable` / `lsp_disable` set it; `lsp_status` lists the opted-in workspaces, the servers and the bounds in force. The sidebar and `overbridge status` read the same state record.
- **Lazy.** Enabling starts nothing. The first `lsp_*` query starts the server.
- **Freed.** Opting out, icebox, removal and the idle timeout stop the server (the sweep runs every 30 s). Admin, review and orchestration workspaces cannot opt in.
- **Bounds** (the `lsp` section, root config only): `max-servers` 2 across the machine; `on-full: refuse` answers a call that would need a third server with "the machine-wide limit of N language servers is reached" and touches nothing, `evict-idle` stops the least recently used idle server instead; `idle-timeout` 3m; `max-rss` 4GiB, stop-and-restart above it, overridable per entry; `servers` is a list of entries (`lang`, `command`, `extensions`, `init-options`, `max-rss`, ...), with no language named in code.
- **Hooks.** The symbol-grep and whole-file-read nudges, the refuse-once and the post-edit diagnostics read the marker `<meta>/lsp-optin/<ws>` (a stat) and do nothing without it.
- **Measured** (this repo, release probe `ob-lsp/examples/lsp_probe.rs`, 15 s idle window): rust-analyzer idles at 3.4 GiB (3396 MiB) with cold start to ready 10.7 s and 0.5 % idle CPU; typescript-language-server idles at 826 MiB, ready 56 ms after `initialize`, 0.3 % idle CPU. At two servers the ceiling is about 8 GiB (two rust-analyzers at the 4 GiB cap), not 12 x 3.4 GiB = 41 GiB. The simulated twelve-workspace run (`crates/obd/tests/lsp_optin_sim.rs`, a fake process at the process boundary) spawns exactly 2 servers, refuses the other 10 workspaces on every round and never exceeds 2 running.

## 5. Risks

| Risk | Likelihood | Mitigation |
| --- | --- | --- |
| Partial or empty answers early in the session mislead the agent (seen live here) | high | readiness state machine; never answer before Ready; "not-ready" is an explicit answer |
| Memory: servers times worktrees | high | LRU, `max-servers`, rss cap, idle reap, niced indexing, measured defaults |
| CPU contention with `overbridge check` builds | high | separate target dirs, niced, admission via the pressure machinery |
| Stale view after shell edits and branch switches | medium | watcher-driven `didChangeWatchedFiles`; diagnostics carry a freshness stamp |
| rust-analyzer needs `cargo metadata` and proc-macro build, so a cold start in this 50-crate workspace is minutes | high | measured in the spike; warm in background; admission |
| Rules fight the agent | medium | nudge first, once per symbol class, refuse-once only by measurement, auto-demotion |
| Heuristic misreads text search as symbol search | medium | conservative detector (single identifier token only); corpus tests; false-positive metric |
| Hook latency regresses (a socket call in the fast path) | medium | marker-file read only; obd call only for diagnostics, bounded to 300 ms, with a timing record |
| `obd` crashes or is restarted | low | servers are disposable; next call re-warms |
| New dependency or crate count over `budget.toml` | low | no new third-party crates; hand-rolled framing is about 150 lines |
| TypeScript server specifics (syntax-only first phase gives wrong first answers; about 0.9 GB with companions) | high for TS | start TS only after Rust proves out; set the server's initialization option that disables the syntax-only mode; measure |
| Dependence on the in-flight Rust port | medium | see 8 |

## 6. Spike results

See [spikes/lsp-slice.md](spikes/lsp-slice.md) for the full table. Headline, rust-analyzer on this 50-crate workspace: ready in 2.4 to 7.3 s, warm `workspace/symbol` about 12-15 ms, `definition` under 1 ms, edit to first diagnostic 50 ms, **about 1.45 GiB resident per server, flat when idle**, idle CPU about 0. Consequence: queries are cheap, memory is the budget; the default `max-servers` is 3 (about 4.4 GiB), not one per workspace. The server's own diagnostics can be wrong (false type errors seen in this session on code that compiles), so the diagnostics rule labels them as the server's view and `overbridge check` stays the gate.

## 7. Sizing

| Slice | Contents | Estimate (engineer-days) |
| --- | --- | --- |
| S0 | Whole-file-read and symbol-grep nudges to the built-in tool, counters, `--by lsp` skeleton with hook-side fields only | 3 |
| S1 | `ob-lsp` core (framing, router, readiness, policies), one rust-analyzer child under obd, `/lsp/status`, flag | 5 (spike covers about 40% of it) |
| S2 | Native tools (definition by name, symbols, hover, references, diagnostics), `ob-mcp` rows, plugin skill table | 4 |
| S3 | Post-edit diagnostics rule, watcher + `didChangeWatchedFiles`, freshness stamps | 4 |
| S4 | Admission and eviction by pressure and rss, per-worktree target dirs, cleanup on removal | 4 |
| S5 | TypeScript server, config for syntax-only off, tsgo evaluation | 4 |
| S6 | Promotion machinery: metrics fold, auto-demotion, refuse-once | 3 |
| Total | | about 27 |

## 8. Dependency on the in-flight Rust port

`ob-hook` (the Rust hook), `ob-guard`, `ob-mcp` and `obd` are already the runtime for hooks, guard and native tools; the TypeScript hook, guard and nudges are removed. So the design depends on the port only where it is unfinished:

- The server-owning part is **new Rust**, not a port; no TypeScript implementation exists or is wanted.
- The hook rules sit next to `read_nudge.rs` and reuse `ob-shellview` for command parsing; they need the `proto/fixtures/nudge` corpus pattern (a frozen, hand-edited corpus replayed in the crate), since the TypeScript originals no longer exist to record from.
- obd's route/run split, `obd-client`, and `ob-config`'s root layers are in place. The one hazard is `root/mod.rs` exceeding its ceiling: if the port has not yet split that file, the `lsp` block lives in its own module and is read by the consumers through `load_root_layers` the way `agent_gate.rs` does. If a root-config key is rejected by older builds, the schema note ("builds older than the one that added it reject this key") applies.
- Do not start S2 until the `ob-mcp` fan-out and `obd` module-cycle ceilings (`obd` = 17 cycles) are not growing under other ports; coordinate in the ticket.

## 9. Open questions for the user

1. May the nudge in S0 depend on the built-in LSP tool being enabled in the agent's settings (plugin per language), or must it work with only our tools?
2. Is a root-only `lsp` block acceptable (older builds reject the key), or should the flag be an environment variable until the schema lands?
3. Memory budget: how many resident gigabytes may language servers use in total on this machine?
4. Reddit post and comments: not fetchable here; paste them if you want that evidence in the notes.
