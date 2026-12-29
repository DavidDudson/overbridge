+++
title = "Read GitHub through overbridge"
description = "On the next major, agents reach GitHub only through overbridge: the guard refuses gh and api.github.com calls."
weight = 3

[extra]
release = "next major"
+++

## Who is affected

Your skills, extensions or agent instructions run `gh pr`, `gh issue`, `gh run`, `gh search` or `gh api`, or send requests to `api.github.com` with `curl`, `wget` or HTTPie. `gh stack`, `release`, `repo`, `workflow` and `auth` still run.

## Steps

Replace the calls:

| Instead of | Use |
| --- | --- |
| `gh issue view` | `overbridge gh issues <n>...` |
| `gh pr view <n>` | `overbridge gh issues <n> --body --comments`, or `overbridge gh pr-state <n>` |
| `gh pr diff <n>` | `overbridge gh diff <n>` |
| `gh issue list` | `overbridge gh list` |
| `gh issue status` | `overbridge gh list --assignee @me` |
| `gh issue create`, `edit`, `comment`, `close`, `reopen` | `overbridge item create`, `edit`, `comment`, `close`, `reopen` |
| `gh pr create`, `edit`, `ready`, `merge` | `overbridge gh pr create`, `edit`, `ready`, `merge` |
| `gh pr list`, `gh pr checks` | `overbridge gh prs`, `overbridge gh pr-state` |
| `gh pr checkout` | `overbridge checkout <repo> '#<pr>'` |
| `gh run view`, `gh run rerun` | `overbridge ci logs`, `overbridge ci rerun` |
| `gh search issues`, `prs` | `overbridge gh search` |
| `curl https://api.github.com/...`, and any other `gh` form | `overbridge gh api <endpoint>` |
| `gh api -X POST .../requested_reviewers` for Copilot | `overbridge pr request-reviews` |

For anything these do not cover, use `overbridge request`.

## Check

Start a workspace with `OVERBRIDGE_NEXT=1` and run your skill. No call is refused.

## Go back

Unset `OVERBRIDGE_NEXT`, or move from a nightly build back to a stable release.
