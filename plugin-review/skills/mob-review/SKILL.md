---
name: mob-review
description: 'Run the review panel over a PR or branch; a PR URL, number, item id or branch is checked out first. Use for "mob review", "review this PR", "review-pr <thing>".'
requires: gh-stack
---

# Mob Review: staff-engineer review panel

> Prerequisite: the `gh-stack` skill. Call `mcp__overbridge__prereqs {}` first; if it fails, stop and tell the user to install it.

Spawn every in-scope `persona-*` reviewer (narrow, non-overlapping specialists) in parallel over one diff, then aggregate their findings into one ranked report.

## Extensions

At each step marked `ext: <phase>`, call `mcp__overbridge__skill_begin {"skill": "mob-review", "phase": "panel"}` once, before the first step (it also checks prereqs and returns the workspace, claims and config). `ext.<phase>` in its JSON is that phase's text, left out when empty: follow it at the step as well as this skill. If `ok` is false, report `error` and stop; run `next` only to show the cause. Where the two conflict, the extension wins. Its phases: `panel`.


## Stages

Each stage is a file in this skill's base directory (shown when it loads). Read it when you reach the stage, not before. Step numbers are stable; other skills cite them.

| Step | File | Read when |
|---|---|---|
| 0b Check out a PR from a handle (URL, number, item id, branch), claim it, then run the panel | `checkout.md` | when given a handle for a PR that is not checked out here; skip when reviewing the branch that is checked out |
| 0 Clean thread | this file, below; `thread.md` | `thread.md` only when arriving from a long session that wrote the code |
| 1 Resolve target and compute the diff scope (`mcp__overbridge__review_plan`) | `scope.md`; `scope-cases.md` | `scope.md` always; `scope-cases.md` on a dirty tree with no commits, a branch behind its base, or a PR |
| 2 Select the panel (with the panel table of personas and guards) | `panel.md` | always |
| 3 Spawn the personas and `code-review`, and run `overbridge review coderabbit` | `spawn.md` | always |
| 4 Aggregate (`overbridge review aggregate`) | `aggregate.md`; `aggregate-cases.md` | `aggregate.md` always; `aggregate-cases.md` with Copilot review bodies saved or PRs stacked above |
| 5 Report once | this file, below | always |
| 6 Apply the simple findings, then record outcomes (`overbridge review outcome`) | `apply.md` | only on your own code (the plan's `own`); skip on someone else's |
| 7 Persona calibration | `calibrate.md` | after Step 5, only when the run showed a persona signal: a finding contradicting a documented convention, one dropped as off-lane, a persona that returned `inScope:false` or was wrongly skipped, or the same low-value nit again. With none of these, skip it and say "no persona changes." |

## Step 0: Run the panel in a clean thread

**Arriving from a session that just wrote the code** (`loop-item`, or any long thread): read `thread.md` first. **Fresh or short thread** (a review by handle, a session opened to review): straight to Step 1 (`scope.md`).

## Step 5: Report once

Call `ReportFindings` a single time with the aggregated, ranked findings:

- Report the change-requested and future findings of `findings` (`summary.top` holds the first), most-severe first. Nits get no entry: after the table below, print one line per reviewer from `summary.nits`, `<reviewer>: <count> nits (<ids>)`. The full list stays in `findings` and `aggregate.json`.
- A finding several reviewers raised (`reviewers`) is one row naming them all.
- `summary`: prefix the tier and persona (`coderabbit-cli` for CodeRabbit), e.g. `[Change Requested] (a11y) icon button has no accessible name`.
- `category`: the persona slug (so findings group by reviewer in the UI).
- `file`, `line`: from the finding.
- `failure_scenario`: the finding's `detail`, plus `suggestion`, then `Proof: <proof>`, or `Unproven: no trigger steps` on a finding marked `unproven`. Keep the personas' GitHub links to `main` intact. If a finding cites out-of-diff code as a bare `path:line`, convert it to a link first (resolve the line on `origin/main`).

Then print the `table` from Step 4's output as it is (a code block), and each line of `notes` under it. Counts in the table are before triage: when triage dropped or downgraded anything, add one line, `Triage dropped N and downgraded M (<persona>: n, …).`, and when later PRs in the stack fixed anything, `Fixed later in the stack: N (<PR title>: n, …).` Don't list the findings themselves.

If every persona is clean, say so plainly. 

## Hold mode

A review environment (a workspace named `review-<repo>-<n>`, started with a prompt saying "hold mode") reviews someone else's PR for the user to decide on. Run Steps 1 to 5, then:

1. Skip Step 6 even though the branch is not yours to fix: edit, commit, push and post nothing.
2. Write `<SCRATCH>/notes.json`: `{"does": "<two or three sentences: what the PR does>", "checked": [{"check": "<what you checked>", "result": "<what you found>", "ok": true, "command": "<the local check you ran>"}], "skim": "<which files or lines are safe to skim, and why>", "changes": [{"file": "<path in the repo>", "lines": [<first>, <last>], "why": "<what changes here and why it matters>"}]}`. `changes` are the few key changes of the PR, most important first, with line numbers of the PR head; leave `lines` out for a whole file. List only checks the panel or you did, with `ok: false` where one found a gap. Add `command` only when the check was a local test, lint, typecheck, format or build run: the command that ran, without its `overbridge check <repo> --` prefix, such as `cargo test -p app`, with no secrets. Leave `skim` empty when nothing is safe to skim.
3. Call `mcp__overbridge__review_hold {"dir": "<SCRATCH>", "summary": "<two or three sentences: the panel's overall take>"}`. The summary is posted as the review's body; `notes.json` is never posted. It keeps the findings for the user, who toggles, approves or posts them from the window.
4. Stop. Never run `gh pr review`, `gh pr comment` or `overbridge gh api` writes: `overbridge review post` is the only way feedback leaves, and the user triggers it.

## Notes

- Personas never edit. Only this orchestrator applies fixes, in Step 6, and only on your own code.
- Personas can be invoked alone (e.g. `persona-security`); this skill is the full sweep.
- `overbridge review aggregate` records each run in the workspace history; `mcp__overbridge__review_stats` shows each reviewer's runs, hit rate and findings: evidence for trimming or merging a persona.
- `coderabbit-cli` is a reviewer like the personas (`review.coderabbit` in overbridge.yml; `review.exclude: [coderabbit-cli]` or `enabled: false` leaves it out). It is the CodeRabbit CLI, not a subagent: Step 3 runs it through `overbridge review coderabbit`.
- Skills this one calls: `code-review` (built in). Optional: `merge-main` and `pickup` from the `overbridge` plugin, when installed.
