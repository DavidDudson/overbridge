+++
title = "Read GitHub through overbridge"
description = "On the next major, the guard refuses raw gh issue commands, single PR reads and raw CI log reads in workspaces."
weight = 3

[extra]
release = "next major"
+++

## Who is affected

Your skills, extensions or agent instructions run `gh issue ...`, `gh pr view` or `gh pr diff`, read run or job logs with `gh`, or request a Copilot review with `gh api`.

## Steps

Replace the calls:

| Instead of | Use |
| --- | --- |
| `gh issue view` | `overbridge gh issues <n>...` |
| `gh pr view <n>` | `overbridge gh issues <n> --body --comments`, or `overbridge gh pr-state <n>`; `--comments` and `--json author` still run |
| `gh pr diff <n>` | `overbridge gh diff <n>` |
| `gh issue list` | `overbridge gh list` |
| `gh issue status` | `overbridge gh list --assignee @me` |
| `gh issue create`, `edit`, `comment`, `close`, `reopen` | `overbridge item create`, `edit`, `comment`, `close`, `reopen` |
| `gh run view --log` | `overbridge ci logs` |
| `gh api -X POST .../requested_reviewers` for Copilot | `overbridge pr request-reviews` |

For anything these do not cover, use `overbridge request`.

## Check

Start a workspace with `OVERBRIDGE_NEXT=1` and run your skill. No call is refused.

## Go back

Unset `OVERBRIDGE_NEXT`, or move from a nightly build back to a stable release.
