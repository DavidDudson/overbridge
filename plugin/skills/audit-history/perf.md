# Perf mode: recommend where to get time back

Read-only: read recorded history, propose changes. Edit and file nothing unless asked.

## 1. Gather

Use a window long enough to be typical (a week), and say which one you used.

```text
mcp__overbridge__history {"by": "repo", "hours": "168"}     # check runs per repo, with groups and full commands
mcp__overbridge__history {"hours": "168"}                   # rows of {ws, summary}: Claude time split, tools, check groups
mcp__overbridge__history {"by": "repo", "hours": "24"}      # the same, for today only
mcp__overbridge__history {"by": "queue", "hours": "168"}    # check-queue pressure by hour: depth, waits, cap vs gate
mcp__overbridge__history {"by": "prs", "hours": "168"}      # per PR: time to green, review wait, rework, cost
mcp__overbridge__history {"by": "denials", "hours": "168"}  # refused tool calls per rule: source, count, workspaces hit, last seen
mcp__overbridge__history {"idle": true}                     # claims with no turn in perf.idle-days days
```

`--by repo` matters most: repo tools (`check`, `lint`, `test`, `typecheck`, `build`) are what can be
optimised. Each group is the task a command ran (`just check` is `check`), and `fulls` holds the full command lines
behind it. Claude's own time (model, tools) is in the per-workspace output under `summary` (`summary.permissionMs`); it cannot be attributed to a repo.

No history: say so and stop. It fills as Claude and `overbridge check` run.

## 2. Find the time

Work out per repo and group, from the JSON (percentages are of that repo's check time):

| Signal | Where it shows | What it means |
| --- | --- | --- |
| Big share of run time | `ms` / repo `ms` | Optimise first. A group at 50% or more of a repo's check time is the target. |
| Many runs | `count` | A cheap run repeated often costs as much as one slow run. Multiply `count` by the mean. |
| Queue wait | `queuedMs` against `ms` | Runs wait for a slot. Queue time near or over run time says the machine, `check-queue.max-parallel`, `max-cpu-percent` or `max-load-percent` is the limit, not the tool. |
| Failures | `failed` against `count` | A failed run that was fixed and rerun doubled its cost. Many failures on one group: run the cheaper check first. |
| Overlapping groups | `fulls` of two groups | `check` that already runs `lint` and `test` makes separate `lint` and `test` runs duplicate work. |
| Queue pressure | `--by queue`: `capMs` against `gateMs`, by hour | `capMs` dominant: every `check-queue.max-parallel` slot was taken; raise the cap if the load allows or stagger busy hours. `gateMs` dominant: check `waitsMs.memory` first; if it dominates, weigh `check-queue.heavy-memory-floor-mb` against free memory. Otherwise the CPU/load gate held runs back; the machine is the limit, not the cap. |
| Heavy slot | `--by queue`: `waitsMs.heavy` and `waitsMs.headOfLine` against `queuedMs` (the `wait by cause` line) | Most of the wait: heavy checks queue for the `check-queue.heavy-max-parallel` slot (default 1), and light checks wait behind a heavy one at the head. Raise `heavy-max-parallel` if the CPU and memory allow, keeping `heavy-threads` at 1 (its floor) so the extra heavy runs fit. `unattributedMs` is wait from records older than the split, or not measured. |
| Slow to green | `--by prs`: open to first green | CI or the first local check is slow or flaky; compare with the PR's reruns before blaming the tool. |
| Rework | `--by prs`: turns, check reruns, commits after open | Many reruns after a failure: run the cheaper check first. |
| Review wait | `--by prs`: ready to first review | Not a tool problem: name it, do not "fix" it. |
| Idle claims | `--idle` | Workspaces holding a branch with no turns: icebox them (`overbridge icebox`): the claim stays, the tab and processes go. |
| Permission prompts | per-workspace `summary.permissionMs` | Waiting on approval. Recommend an allow rule for the repeated command. |
| User wait | per-workspace `summary.userMs` | Claude idle while the user is away. Not a tool problem: name it, do not "fix" it. |

Read the full command, not just the group. It shows what to change: a missing cache, a whole-repo run where an affected-only one exists, or a serial run that could be parallel.

## 3. Recommend

Rank by estimated time back per week (runs × time saved per run). For each, give:

- **What:** the group and repo, with its share (`check 61.3% of app's 4h10m`).
- **Why it is slow:** one line from the signals above, quoting the full command.
- **Change:** one concrete step. Examples:
  - Split a slow check into a fast pre-push subset and a full CI one.
  - Run only the affected tests.
  - Cache the build (a missing remote or local cache shows as the same build running in every workspace).
  - Raise `check-queue.max-parallel` when queue wait dominates and the load allows.
  - Drop a group another includes.
  - Add a permission rule for a command approved over and over.
- **Estimate:** time back per week, and how sure you are. Say when it is a guess.

Never recommend a change that skips verification in the repo's CI. Fast local checks are a subset, not a replacement.

## 4. Report

Give a table of at most five. Then add one line on what you did not look at (a repo with no check runs, a window with too little data). Offer to file the biggest as a tech-debt item (`loop-item --tech-debt`); do not file it unasked.
