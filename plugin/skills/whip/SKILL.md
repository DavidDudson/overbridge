---
name: whip
description: 'Orchestrator only: send each workspace with outstanding work a "continue" message. `--revisit` asks stale branches if still relevant; `--dry-run` prints only. Use for "whip", "nudge everyone", "revisit".'
disable-model-invocation: true
requires: gh-stack
---

# Whip

> Prerequisite: the `gh-stack` skill. Run `overbridge prereqs` first; if it fails, stop and tell the user to install it.

Send a plain "continue" to every workspace Claude that still has something to finish. The orchestrator only coordinates: read git and GitHub, decide, and send messages. Change nothing else. The one thing you start is a workspace for an open PR that needs the user and that no workspace holds (step 3).

## Where it runs

The orchestrator: `$OVERBRIDGE_TAB` is set, `$OVERBRIDGE_NAME` is empty, and `mcp__overbridge__whoami` names no workspace. Inside a workspace the guard blocks the other workspaces, so say so and stop.

The orchestrator guard blocks shell loops, command substitution and redirects. You need none of them: `mcp__overbridge__whip_plan` does the reading. Never try to work around the guard.

## Arguments

- `--dry-run`: build and print the table, send nothing.
- `--revisit`: read `revisit.md` (beside this file) and follow it instead of the steps and rules below. "Where it runs" and `--dry-run` apply to it too.

## 1. Plan

```text
mcp__overbridge__whip_plan {}
```

It reads the state file, git in each claimed worktree and one cached `pr-state` per repo (it judges every layer of a stack). It prints a row per workspace: `ws`, `agent`, `send`, `reason`, `lines`, `proposals` and `prs`. It sends nothing. `"draft-hold-hours": N` overrides the root `watch.draft-hold-hours` (24; 0 holds none).

- `send: true`: `lines` are the findings, in the order the message lists them. These are proposals waiting on the user, draft, conflict, review feedback, behind, red build, uncommitted changes, commits with no PR, and item not yet shipped.
- `send: false`: `reason` says why it is done or waiting. Values are `detached, no claim`, `on main, no changes`, `merged`, `mergeable, awaiting merge`, `CI running`, `pending (blocked)`, `pending (UNKNOWN)`, `held draft` and, for a held workspace, `paused`, `iceboxed` or `in local review`.
- When `reason` is `held draft`, say "held draft" in the table's reason. The plan leaves out a held draft's draft, conflict, behind and red-build lines, because a fix only starts CI on a draft nobody is moving. The user wakes one from the PR's More menu in the window, or asks its workspace directly.
- A workspace with proposals is never skipped.

## 2. Match sessions

Call `ListAgents`. A session is named for its workspace (the launcher passes `--name <ws>`), so match by that name. An older session has an auto name, sometimes the workspace plus a two-character suffix (`ws5-37`): accept `<ws>-<two hex chars>` too. Several rows for one workspace are separate sessions. Pick the one started most recently and note the others.

Skip a `send: true` workspace with no matching row, with reason "no session" (say `mcp__overbridge__tab {"workspace": "<ws>"}` reopens it). Send to a `busy` session too: the message queues until its turn ends. Note `busy` in the table.

## 3. Open PRs no workspace holds

A PR whose workspace was removed, or that was opened outside overbridge, has no session to message and no watch. Give every open PR of the user's a decision and record it:

```text
mcp__overbridge__prs_triage {}  # writes <meta>/pr-triage.json
```

Each entry has a `decision`:

| decision | what to do |
| --- | --- |
| `silenced` | nothing: the user silenced it, and the record says so |
| `claimed` | nothing here: steps 1 and 2 cover its workspace (if the reason has `paused`, `iceboxed` or `in local review`, say `overbridge thaw <ws>` brings it back) |
| `watched` | nothing: the watch reopens its workspace when a trigger fires |
| `waiting` | nothing: CI, a reviewer or the merge queue |
| `pickup` | start a workspace for it (below) |
| `unregistered` | report it: its repo needs `overbridge repo add` first |

If the record has an `error`, the @prs list could not be read fresh (`listAt` says when it last was). A `pickup` may then be a PR that has since merged or been claimed. Start none, and list them with the error under the table.

Otherwise, unless `--dry-run`, start a workspace for each `pickup` entry, as the orchestrator brief says for a PR with no workspace:

1. Find its head branch: `overbridge gh api 'repos/<owner>/<repo>/pulls/<n>' --jq .head.ref`.
2. Find its item: `mcp__overbridge__item_from_branch {"branch": "<branch>"}` (`null` when it names none).
3. Call `mcp__overbridge__start {"repo": "<repo>", "ids": ["<id>"], "prompt": "/pickup <url>"}`. `<repo>` is the entry's `registeredRepo`. With no item, pass `"task": "pr-<number>"` instead of `ids`.

If `start` refuses because another workspace holds the branch, message that workspace's session as in step 4 instead.

## 4. Send

With `--dry-run`, go to step 5. Otherwise send one `SendMessage` per outstanding workspace, to the matched session row's name. The message is a plain continue. It names what is outstanding and nothing else:

```
Continue. Outstanding in <ws>:
- <one line per finding in `lines`, with the PR title and number, the branch, the repo>

Carry on from your handoff if you have one (`read-handoff` after a clear), otherwise from where you are.
Don't stop to confirm reversible steps. Stop and say so only when something needs the user: plan approval
(`loop-item` always asks), a human review thread to answer, a decision the handoff left open, or a failure that is neither from this branch nor red on the default branch (the `pickup` skill's `ci.md`, "Red on the default branch", needs no one).
```

Never tell a session to undraft, mark ready, merge, publish, release, force-push or close anything. The auto-mode classifier in the workspace denies those, so the session stalls. The session and the user, not the whip, decide which of those steps a PR takes next. Don't restate the handoff or guess at the fix.

## 5. Report

Print one table: every workspace in `mcp__overbridge__status {"all": true}` order, then one row per `pickup` and `unregistered` triage entry. For a triage row, ws is the workspace started, or `–`, and sent is `started`, `refused` or `dry-run`.

```
| ws | session | sent | reason |
| --- | --- | --- | --- |
| gh-app-12 | gh-app-12-3f (busy) | sent | PR #12 "Add thing" draft; dirty app |
| ws5 | ws5-e3 | skipped | mergeable, awaiting merge |
| ws7 | – | skipped | no session (overbridge tab ws7) |
```

For a workspace row, `sent` is `sent`, `skipped`, or `dry-run` when nothing was sent. The reason is the plan's reason, or the findings for a sent one. Under the table, add one line for each odd case:

- a workspace with several sessions (say which one was used)
- a `pending (UNKNOWN)` row (GitHub is still computing)
- a repo whose PR read failed (its PRs are missing from `prs`)

## Rules

- Stay read-only apart from `overbridge start` for a `pickup` PR. Run no `overbridge checkout`, `mcp__overbridge__pr_record`, `overbridge gh pr edit`, `overbridge gh pr ready`, `overbridge gh pr merge` or git write. A step that seems to need one belongs to the workspace session, so put it in the message as a finding, not as an instruction.
- Don't message the orchestrator itself, and don't message a session twice in one run.
- Don't message a done workspace "just in case". A session told to continue with nothing to do spends its context deciding that.
