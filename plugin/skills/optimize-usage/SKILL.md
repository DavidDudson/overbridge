---
name: optimize-usage
description: Read the last 7 days of `overbridge history` and propose where to cut waste, whether that is trimming or merging skills, or speeding up individual Bash commands and checks. Use when the user says "optimize-usage", "optimise my usage", "what should I trim", "which skills are worth keeping", "which commands are slow", "speed up my bash commands", or asks for improvements from the Stats (@perf) tab.
---

# Optimize usage

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

Read-only. It reads recorded history and proposes changes. It edits and files nothing unless asked, and never applies machine config (nix-home, `config.yml`, `settings.json`): propose it and ask. For one slow repo check in depth hand off to `perf-recommend`.

## 1. Gather (7 days)

Run these as tool calls in one script. Big replies are saved to a file: read it with `jq`, never dump it.

```sh
overbridge history --hours 168 --by total --json      # time split, tools, bash classes, skills, checks, groups, tokens, compaction, subagents
overbridge history --hours 168 --by context --json    # context added per tool and per load source (skill/agent listings, memory, nested rules, hooks)
overbridge history --hours 168 --by queue --json      # check-queue wait by cause (queue, headOfLine, heavy, cpu), per hour, maxParallel
overbridge history --hours 168 --by commands --json   # every Bash and check command: label, cls, count, ms, maxMs, failed, fulls
overbridge history --hours 168 --by calls --slower-than 1m --json   # slow calls (also --failed, --retried, --larger-than 50k, --tool bash|repl)
overbridge history --hours 168 --by failures --json   # failure class by command (exit 75 = check gave up waiting)
overbridge history --hours 168 --by skills --json     # tokens and cost per skill
overbridge history --hours 168 --by hooks --json      # hook latency (runs on every tool call)
overbridge history --hours 168 --by cache --json      # Nx hit/miss/replay, startup, daemon on/off
overbridge history --hours 168 --by gates --json      # git commit/push time and how much follows a check
overbridge history --hours 168 --by blocked --json    # time blocked on queue, ci, user
overbridge history --hours 168 --by retries --json    # repeated calls
```

Also `--by jobs` (background jobs: cpu, children, gh calls), `--by scripts`, `--by patterns`, `--by output`, `--by denials`, `--by repo`, `--by prs`. Bash history keeps a program and, for task runners, the task; check runs keep the whole line in `fulls`. The Turns pane (`t`) shows turn categories live. State the window. No history: say so and stop.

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

Hand slow single checks to `perf-recommend`.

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

Only when section 3 shows queue wait. Read, do not change: `nproc`, `free -g`, `uptime` against `maxParallel`, and the root `config.yml` `check-queue` block (`max-parallel`, `heavy-max-parallel`, `threads`, `heavy-threads`, `heavy-memory-mb`, `max-load-percent`, `max-cpu-percent`, `reclaim`); then the `nix-home` repo (`ws checkout nix-home <branch>`) for Nix, bun and Nx cache settings, inotify limits and hooks. Compare peak-hour load with core count: a load far under the cores with `headOfLine` high means the limits are too tight, not the machine too small. Check memory per heavy run (`heavy-memory-mb`) times the parallelism you would propose. Give each change as a concrete value with the evidence; mark guesses. Ask before any change.

## 7. Report

A table of at most seven proposals ranked by hours or words saved per week: **what**, **evidence** (numbers from the JSON), **change** (one concrete step), **estimate** (say when a guess). Then one line on what you could not judge. Never propose skipping verification CI runs. Offer to file the biggest (`loop-tech-debt`) or run `distill`; do neither unasked.
