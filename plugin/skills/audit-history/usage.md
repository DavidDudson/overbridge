# Usage mode: optimize usage

Read-only. It reads recorded history and proposes changes. It edits and files nothing unless asked, and never applies machine config (nix-home, `config.yml`, `settings.json`): propose it and ask. For one slow repo check in depth hand off to `perf.md`.

## 1. Gather (7 days)

Run as tool calls in one script. Big replies are saved to a file: read it with `jq`, never dump it. First pass:

```text
mcp__overbridge__history {"hours": "168", "by": "total"}     # time split, tools, bash classes, skills, checks, groups, tokens, compaction, subagents
mcp__overbridge__history {"by": "capacity"}                    # active workspaces each repo runs well (ideal, max, wait by count)
mcp__overbridge__history {"hours": "168", "by": "queue"}     # check-queue wait by cause (queue, headOfLine, heavy, cpu, memory), per hour, maxParallel
mcp__overbridge__history {"hours": "168", "by": "context"}   # context added per tool and per load source (skill/agent listings, memory, nested rules, hooks)
mcp__overbridge__history {"hours": "168", "by": "commands"}  # every Bash and check command: label, cls, count, ms, maxMs, failed, fulls
```

Pull the rest only when a signal points there:
- `--by failures`: failure class (exit 75 = check gave up waiting).
- `--by skills`: tokens and cost per skill.
- `--by hooks`: hook latency (runs on every tool call).
- `--by cache`: Nx hit/miss/replay, daemon; check reuse, text output only.
- `--by flaky`: flaky commands (a fail and a pass on one tree) and time spent rerunning after a failure.
- `--by gates`: git commit/push time, `afterCheck`.
- `--by recommended`: how often the recommended option was picked, by skill and question header.
- `--by blocked`, `--by retries`.
- `--by calls --slower-than 1m` (also `--failed`, `--retried`, `--larger-than 50k`, `--tool bash|repl`).

Also `--by jobs` (background jobs: cpu, children, gh calls), `--by gh` (GitHub requests and points per caller and resource), `--by scripts`, `--by patterns`, `--by output`, `--by denials`, `--by repo`, `--by prs`, `--by ci` (CI cost, `--group ws|workflow|job|check`), `--by cost` (CI plus token cost and time per workspace, `--armada <name>` for one armada). Bash history keeps a program and, for task runners, the task; check runs keep the whole line in `fulls`. State the window. No history: say so and stop.

## 2. Where the time went

Lead the report with this, in hours, from `--by total`: `turnMs` split into `modelMs`, `toolMs`, `permissionMs`; then `questionMs`, `blockedMs`, `idleMs`/`awayMs` (the person, not a fault). Then split `toolMs` by `tools` (Poll, REPL, Bash, Read, Agent, mcp) and the check share: `checks[kind]` run `ms` against `queuedMs`, and `failed`/`count`. Say what dominates: queue wait, check run time, rerun failures, permission prompts, or waiting. Rank everything below by hours saved.

## 3. Checks and the queue

From `--by queue`: `waitsMs` by cause, the hours with the most `queuedMs` and `maxDepth`, `maxParallel`. From `--by failures`: `overbridge check` `exit 75` count, and `check test|lint|typecheck` classes.

| Signal | Proposal |
| --- | --- |
| `headOfLine` dominates `waitsMs` | Heavy lane is the bottleneck: raise `check-queue.heavy-max-parallel` (default 1) if section 6 shows spare CPU and memory. |
| `heavy`/`cpu` dominate | Machine bound: lower `threads`/`heavy-threads`, or fewer parallel workspaces in busy hours. |
| Many exit 75 | Callers gave up and reran: the wait cap or depth is too high for the hour; stagger `start --many`, raise capacity, never loop reruns. |
| `failed`/`count` high for test or typecheck | Failed runs cost a rerun each. Run the narrowest scope first (`--changed`, spec path), use `--quiet`/`--tail`/`--grep`, add `check-inputs` globs so unchanged passes replay. |
| `--by cache` shows 0 hits, daemon off | Check `NX_CACHE_DIRECTORY` is shared per repo and `inputs` are stable; a miss on unchanged code is a cache key problem. |
| `--by gates`: commit/push p95 high, `afterCheck` high | A hook reruns work a check already did: use `pre-commit.run` so the agent push runs it once. |
| Big `maxMs` against a small mean | Outlier (cold cache, network, hung call): find what differed before tuning. |

Hand slow single checks to `perf.md`.

## 4. Context and tokens

From `--by total` (`tokens`, `compaction`: `count`, `gapTurns`; `subagents` by type) and `--by context`:

| Signal | Proposal |
| --- | --- |
| A tool tops `tools[].added` (often Poll, REPL) | Its results fill the context: cap output, use `--quiet`/`--tail`, wait for the pushed wake-up instead of polling. |
| `loads` `memory`/`nested` large or repeated per workspace | Trim that CLAUDE.md or `.claude/rules` file, or scope the rule with `paths` so it loads only where needed. Tokens × loads is the cost. |
| `skills`/`agents` listing load is big | Fewer or shorter skill descriptions; remove unused skills (section 5). |
| Hook loads (`UserPromptSubmit`, `PostToolUse`) large | Shorten or stop that hook's additional context. |
| Many auto `compaction`, small `gapTurns` | Context fills fast: fix the largest source above, or split the work. |
| One `subagents` type costs much for little | Run it less or on a cheaper model. |
| Bash class `git`/`other` with many `gh issue|pr|api|run` calls | Use the bulk cached tools: `gh_issues`, `pr_context`, `pr_status`, `item_brief`, `skill_begin`, `ship_prepare`. |
| `--by hooks` slow p95, `--by jobs` high cpu or gh calls | Hook or background job cost lands on every call: report the worst. |
| Many Bash `cat`/`head`/`sed -n`/`rg` loops, failed Read (`not found`) | Use Read with offset and limit, Grep; fix the path source. |

Rank skills by `usd`, else `tokens`. `usd` is absent without `prices` in the root config: say so, never read 0 as free.

## 5. Skills

List installed skills (the plugins' `skills/` folders and the repo's `.claude/skills`) with `wc -w` each `SKILL.md`. If you cannot find them, say so.

| Signal | Proposal |
| --- | --- |
| Invoked often and long | `distill`: every call loads the file. Saving is words × calls. |
| 0 invocations in 7 days | Remove or merge; check its description first. Rare but critical skills (incident, release) stay. |
| Two skills always invoked together | Merge, or one calls the other. |
| High `tokens` in `--by skills` | Distill, or split so only the needed part loads. |

## 6. Machine

Only when section 3 shows queue wait. Read, do not change:
- `nproc`, `free -g` and `uptime` against `maxParallel`.
- The root `config.yml` `check-queue` block (`max-parallel`, `heavy-max-parallel`, `threads`, `heavy-threads`, `heavy-memory-mb`, `heavy-memory-floor-mb`, `max-load-percent`, `max-cpu-percent`), and the root `reclaim` block.
- Then the `nix-home` repo (`mcp__overbridge__checkout {"repo": "nix-home", "ref": "<branch>"}`) for Nix, bun and Nx cache settings, inotify limits and hooks.

Compare peak-hour load with core count. A load far under the cores with `headOfLine` high means the limits are too tight, not the machine too small. Check memory per heavy run (`heavy-memory-mb`) times the parallelism you would propose. Give each change as a concrete value with the evidence; mark guesses. Ask before any change.

## 7. Report

Give a table of at most seven proposals, ranked by hours or words saved per week. Columns: **what**, **evidence** (numbers from the JSON), **change** (one concrete step), **estimate** (say when a guess). Then one line on what you could not judge. Never propose skipping verification CI runs. Offer to file the biggest (`loop-item --tech-debt`) or run `distill`; do neither unasked.
