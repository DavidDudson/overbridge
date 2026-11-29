---
name: mob-review
description: Run the full staff-engineer review panel over a PR or branch. Spawns every in-scope persona reviewer plus Claude's built-in /code-review at medium effort in parallel against the diff, aggregates one ranked report, then applies the small clear-cut fixes when the branch is your own (report-only on someone else's). The panel comes from `review.personas` / `review.exclude` in overbridge.yml; with no config each persona's diff-signal guard decides. Use when the user says "mob review", "mob-review", "review this PR", "run the panel", "full review", or wants a broad multi-lens review of the current branch or a given PR.
requires: gh-stack
---

# Mob Review: staff-engineer review panel

> Prerequisite: the `gh-stack` skill. Run `overbridge prereqs` first; if it fails, stop and tell the user to install it.

Spawn every in-scope `persona-*` reviewer in parallel over one diff, then aggregate their findings into a single ranked report. Each persona is a narrow, non-overlapping specialist; this skill is the orchestrator.

## Extensions

At each step marked `ext: <phase>`, run `overbridge ext mob-review <phase>` before the step and follow what it prints as well as this skill. Where the two conflict, the extension wins. It prints nothing when there is no extension. Its phases: `panel`.


## Stages

Each stage is a file beside this one (this skill's base directory, shown when it loads). Read a stage's file when you reach it, not before; step numbers are stable, other skills cite them.

| Step | File | Read when |
|---|---|---|
| 0 Clean thread | this file, below; `thread.md` | `thread.md` only when arriving from a long session that wrote the code |
| 1 Resolve target and compute the diff scope | `scope.md`; `scope-cases.md` | `scope.md` always; `scope-cases.md` on a dirty tree with no commits, a branch behind `main`, or a PR |
| 2 Select the panel (with the panel table of personas and guards) | `panel.md` | always |
| 3 Spawn the personas and `code-review` | `spawn.md` | always |
| 4 Aggregate | `aggregate.md`; `aggregate-cases.md` | `aggregate.md` always; `aggregate-cases.md` with Copilot comments saved or PRs stacked above |
| 5 Report once | this file, below | always |
| 6 Apply the simple findings | `apply.md` | only on your own code (Step 1's ownership check); skip on someone else's |
| 7 Persona calibration | `calibrate.md` | after Step 5, only when the run showed a persona signal: a finding contradicting a documented convention, one dropped as off-lane, a persona that returned `inScope:false` or was wrongly skipped, or the same low-value nit again. With none of these, skip it and say "no persona changes." |

## Step 0: Run the panel in a clean thread

A panel run at the tail of an implementation session pays for that whole history on every turn. **Arriving from a session that just wrote the code** (`loop-item`, or any long thread): read `thread.md` first. **Fresh or short thread** (`/review-pr`, a session opened to review): straight to Step 1 (`scope.md`).

## Step 5: Report once

Call `ReportFindings` a single time with the aggregated, ranked findings:

- Order most-severe first (all change-requested, then nit, then future).
- `summary`: prefix the tier and persona, e.g. `[Change Requested] (a11y) icon button has no accessible name`.
- `category`: the persona slug (so findings group by reviewer in the UI).
- `file`, `line`: from the finding.
- `failure_scenario`: the finding's `detail`, plus `suggestion`. Keep the personas' GitHub links to `main` intact. If a finding cites out-of-diff code as a bare `path:line`, convert it to a link first (resolve the line on `origin/main`).

Then print a compact coverage table:

```
Persona            CR  Nit  Future   Status
a11y                1    2       0   ran
security            0    0       0   ran (clean)
database            —    —       —   skipped (no migration changes)
pr-size             —    —       —   skipped (review.exclude)
...
code-review         1    0       0   ran (medium)
```

Counts are after the Copilot filter and triage. When the filter dropped anything, add one line under the table: `Dropped N findings Copilot already raised (<persona>: n, …).` When triage dropped or downgraded anything, add: `Triage dropped N and downgraded M (<persona>: n, …).` When later PRs in the stack fixed anything, add `Fixed later in the stack: N (<PR title>: n, …).` Don't list them.

If every persona is clean, say so plainly. A clean panel is a valid result.

## Notes

- The personas are read-only: they review, never edit. Applying fixes is this orchestrator's job in Step 6, and only on your own code.
- Personas are independently invocable too (e.g. just `persona-security`). This skill is for the full sweep.
- Scale is bounded by the diff: a small PR launches few personas, a broad one many.
- Skills this one calls: `code-review` (built in). Optional: `merge-main` and `resolve-feedback` from the `overbridge` plugin, when installed. Nothing here needs `pickup`.
