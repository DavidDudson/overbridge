---
name: audit-everything
description: 'Run every audit (arch, vulns, CI, review, usage, perf and asks history, security) and merge them into one ranked report. Use for "audit everything", "full health check".'
disable-model-invocation: true
---

# Audit everything

```
run the audits in parallel → merge and rank → one report  [STOP: user approves] → file or fix
```

Nothing is filed, edited or fixed before the user approves.

## Arguments

Free text, all optional: audits to leave out, or a focus to pass to each audit. Default: every audit on this worktree's repo, each with its own defaults.

## The audits

Each row is one audit. Paths are relative to this file's folder.

| Audit | Follow |
| --- | --- |
| `arch` | `../audit-arch/SKILL.md` |
| `vulns` | `../audit-vulns/SKILL.md` |
| `ci` | `../audit-ci/SKILL.md` |
| `reviews` | `../audit-history/SKILL.md`, then `reviews.md` beside it, prevention included |
| `usage` | `../audit-history/SKILL.md`, then `usage.md` beside it |
| `perf` | `../audit-history/SKILL.md`, then `perf.md` beside it |
| `asks` | `../audit-history/SKILL.md`, then `asks.md` beside it |
| `security` | [Security review](#security-review) below |

## 1. Run

These skills cannot be invoked by name from here: read each file and follow it.

Start one subagent per audit, except `arch`, all in one message. Then run `arch` in this session, where its queued checks report back. The rules below bind `arch` too: stop after its Step 3, ask nothing and keep its findings as rows.

Give each subagent the absolute paths of its files (or the Security review section as written), the repo and any focus, and these rules:

- Read-only: create, edit, file and rerun nothing on GitHub or in the repo. Scratch files are fine.
- Stop at the audit's report: ask no questions and run no filing or fix step. Where it would ask which mode or option, take its default.
- Return the findings as rows of: finding, evidence with links, impact (high, medium, low), cost (high, medium, low), suggested change. Add what was not checked and why.
- `vulns` also returns its proposed items as Phase 4 lists them: packages with versions and route, alert links and breaking-change flags.
- When the audit cannot run or finish, say `failed` and why. Never fill the gap with guesses.

Do not rerun a failed audit more than once.

## Security review

Review the whole default branch (`git fetch origin`, then `git show origin/<default>:<path>`), not a diff: command and query injection, authentication and authorization, secrets in the tree, path traversal, unsafe parsing of outside input, and settings that fail open. Start from the entry points that take outside input.

Use the categories and false-positive rules of Claude Code's `security-review` skill when the session lists it. It reads only the branch's pending diff, so running it alone is not this audit.

Keep a finding only with a path, a line and a concrete way to exploit it. Never print a secret's value: give its path and kind.

## 2. Merge

- Merge findings that one change would fix into one row, naming every audit that found it and keeping the highest impact.
- Rank by impact, then lowest cost. An exploitable security finding or a reachable runtime vulnerability ranks above everything else.
- Keep numbers, links and breaking-change flags as the audit gave them.

## 3. Report

One report:

1. **Audits**: one row per audit in the table above: `done` with its finding count, `failed` with the reason, or `skipped` when the user left it out. Every audit has a row.
2. **Ranked plan**: `| # | Finding | From | Evidence | Impact | Cost | Suggested change |`
3. **Not checked**: what each audit could not cover.

Publish it as a page when the session can, keeping it private, and link it. A security finding that is not fixed yet is never posted to a public issue, PR or comment.

**Stop here.** Ask with `AskUserQuestion` (multi-select) which rows to act on.

## 4. File and fix

Only for the approved rows:

- Dependency rows: `audit-vulns` Phase 5, from the items it returned. First call `mcp__overbridge__skill_begin {"skill": "audit-vulns", "phase": "create-item,prose"}` and follow the `ext` text it returns.
- Unfixed security findings in a public repo: no issue or PR. Offer a private security advisory.
- Any other row: file it as `audit-arch` Step 4 does.

With nothing approved, or nothing left to run here, finish as `audit-vulns`' Rules say for an audit that ships no PR.
