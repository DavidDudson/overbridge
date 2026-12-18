---
name: whip
description: From the orchestrator, send every workspace with outstanding work (draft or conflicting PR, red CI, review feedback, uncommitted or unpushed commits) a tailored "continue" message, start workspaces for open PRs nobody holds, and print who was sent what and who was skipped. With `--revisit` it instead asks each workspace whose branch is ahead of main whether its commits are still relevant now that main has moved (the old revisit skill). Use for "whip", "nudge everyone", "send continue to all", "revisit", "which branches are ahead of main", "check stale branches". `--dry-run` prints the table only. Orchestrator only.
requires: gh-stack
---

# Whip

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

> Prerequisite: the `gh-stack` skill. Run `overbridge prereqs` first; if it fails, stop and tell the user to install it.

Send a plain "continue" to every workspace Claude that still has something to finish. The orchestrator
only coordinates, so this skill reads git and GitHub, decides, and messages. The one thing it starts is a
workspace for an open PR that needs the user and that no workspace holds (step 3). It changes nothing else.

## Where it runs

The orchestrator: `$OVERBRIDGE_TAB` is set and `$OVERBRIDGE_NAME` is empty, and `overbridge whoami` names
no workspace. Inside a workspace the guard blocks the other workspaces, so say so and stop.

The orchestrator guard blocks shell loops, command substitution and redirects, and you need none of them: `overbridge whip plan` does the reading. Never try to work around the guard.

## Arguments

- `--dry-run`: build and print the table, send nothing.
- `--revisit`: the revisit mode. Read `revisit.md` (beside this file) and follow it instead of the steps below; "Where it runs" and `--dry-run` apply to it as they do here, and its rules are its own.

## 1. Plan

```sh
overbridge whip plan --json
```

It reads the state file, git in each claimed worktree and one cached `pr-state` per repo (every layer of a stack is judged), and prints a row per workspace: `ws`, `agent`, `send`, `reason`, `lines`, `proposals` and `prs`. `overbridge whip plan` without `--json` prints the same as a table. It sends nothing. `--draft-hold-hours N` overrides the root `watch.draft-hold-hours` (24; 0 holds none).

- `send: true`: `lines` are the findings, already in the order the message lists them (proposals waiting on the user, draft, conflict, review feedback, behind, red build, uncommitted changes, commits with no PR, item not yet shipped). Say "held draft" in the table's reason when `reason` is `held draft`: a held draft's draft, conflict, behind and red-build lines are left out, since fixing them only starts CI on a draft nobody is moving. The user wakes one from @prs (`W`) or asks its workspace directly.
- `send: false`: `reason` is why it is done or waiting (`detached, no claim`, `on main, no changes`, `merged`, `mergeable, awaiting merge`, `CI running`, `pending (blocked)`, `pending (UNKNOWN)`, `held draft`, `iceboxed`). A workspace with proposals is never skipped.

## 2. Match sessions

A workspace whose `agent` is `agy` runs Antigravity CLI and has no session in `ListAgents`: send to it in step 4 with `overbridge send <ws> '<message>'` (single quotes: the orchestrator guard refuses a backtick inside double quotes; write a `'` in the message as `'\''`).

For the rest call `ListAgents`. A workspace's session is named for the workspace (its launcher passes `--name <ws>`). Match each workspace to its rows by that name. A session started before that carries an auto name, sometimes the workspace plus a two-character suffix (`ws5-37`): accept `<ws>-<two hex chars>` too. Several rows for one workspace are separate sessions: pick the one started most recently, and note the others.

A `send: true` Claude workspace with no matching row is skipped with reason "no session" (say `overbridge tab <ws>` reopens it). A matched session that is `busy` is still sent to: the message queues until its turn ends. Note `busy` in the table.

## 3. Open PRs no workspace holds

The workspaces are not every open PR: a PR whose workspace was removed, or that was opened outside overbridge,
has no session to message and no watch. Give every open PR of the user's a decision and record it:

```sh
overbridge prs triage --json    # writes <meta>/pr-triage.json
```

Each entry has a `decision`:

| decision | what to do |
| --- | --- |
| `silenced` | nothing: the user silenced it, and the record says so |
| `claimed` | nothing here: steps 1 and 2 cover its workspace (`iceboxed` in the reason: say `overbridge thaw <ws>` brings it back) |
| `watched` | nothing: the watch reopens its workspace when a trigger fires |
| `waiting` | nothing: CI, a reviewer or the merge queue |
| `pickup` | start a workspace for it (below) |
| `unregistered` | report it: its repo needs `overbridge repo add` first |

When the record has an `error`, the @prs list could not be read fresh (`listAt` says when it last was), so a
`pickup` may be a PR that has since merged or been claimed: start none, and list them with the error under the
table. Otherwise, for each `pickup` entry, unless `--dry-run`, start a workspace as the orchestrator brief says for a PR with
no workspace: find its head branch with `gh pr view <url> --json headRefName -q .headRefName`, its item with
`overbridge item from-branch <branch>` (`null` when it names none), then
`overbridge start <repo> <id> --prompt '/resolve-feedback <url>'` (with no item, `--task pr-<number>` instead of the id).
`<repo>` is the entry's `registeredRepo`. If `start` refuses because another workspace holds the branch, message that
workspace's session as in step 4 instead.

## 4. Send

With `--dry-run`, go to step 5. Otherwise one `SendMessage` per outstanding workspace, to the matched
session row's name; an agy workspace gets the same text through `overbridge send <ws> '<message>'` (single quotes: the orchestrator guard refuses a backtick inside double quotes; write a `'` in the message as `'\''`). The message is a plain continue. It names what is outstanding and nothing else:

```
Continue. Outstanding in <ws>:
- <one line per finding in `lines`, with the PR title and number, the branch, the repo>

Carry on from your handoff if you have one (`read-handoff` after a clear), otherwise from where you are.
Don't stop to confirm reversible steps. Stop and say so only when something needs the user: plan approval
(`loop-item` always asks), a human review thread to answer, a decision the handoff left open, or a failure that is not from this branch.
```

Keep it to that. Never tell a session to undraft, mark ready, merge, publish, release, force-push or
close anything: the auto-mode classifier in the workspace denies those, and a message that asks for them
stalls the session instead of moving it. Which of those steps a PR takes next is for the session and the
user, not the whip. Don't restate the handoff or guess at the fix.

## 5. Report

Print one table, every workspace in `overbridge status --all` order, then one row per `pickup` and
`unregistered` triage entry (ws is the workspace started, or `–`; sent is `started`, `refused` or `dry-run`):

```
| ws | session (`agy` for an agy workspace) | sent | reason |
| --- | --- | --- | --- |
| gh-app-12 | gh-app-12-3f (busy) | sent | PR #12 "Add thing" draft; dirty app |
| ws5 | ws5-e3 | skipped | mergeable, awaiting merge |
| ws7 | – | skipped | no session (overbridge tab ws7) |
```

`sent` is `sent`, `skipped`, or `dry-run` when nothing was sent. The reason is the plan's reason, or
the findings for a sent one. Under the table, one line each for anything odd: a workspace with several
sessions (which one was used), a `pending (UNKNOWN)` row (GitHub is still computing), a repo whose PR read failed (its PRs are missing from `prs`).

## Rules

- Read-only apart from `overbridge start` for a `pickup` PR. No `overbridge checkout`, `overbridge pr`, `gh pr edit`, `gh pr ready`, `gh pr merge`, and no
  git write. If a step seems to need one, it belongs to the workspace session, so put it in the message as
  a finding, not as an instruction.
- Don't message the orchestrator itself, and don't message a session twice in one run.
- Don't message a done workspace "just in case". A session told to continue with nothing to do spends
  its context deciding that.
