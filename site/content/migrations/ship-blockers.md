+++
title = "Review feedback, conflicts and failing checks block shipping"
description = "From the next major release, a pull request is not opened, readied or merged while review feedback is open, its base conflicts or a check on its head fails."
weight = 2

[extra]
release = "next major"
+++

Off until the next major release. Turn it on early with `OVERBRIDGE_NEXT=1`.

## Who is affected

You open, ready or merge pull requests through `overbridge gh pr create|ready|merge`, the window's PR actions, auto-merge or ready-on-green.

## What blocks

- An unresolved review thread, a requested change or an undecided finding.
- A conflict with the base, tested against the base fetched from origin.
- A failing check on the head. CodeRabbit's check does not count.
- Any of these that cannot be read.

`overbridge ship prepare` lists them under `blockers`. Pushing stays allowed.

`gh stack submit` is not refused for these. Auto-merge is checked when it is armed, not when GitHub later merges; a required check or branch protection covers that.

## Steps

1. Resolve review threads and get a new review where changes were requested.
2. Merge or rebase the base to clear a conflict, and fix failing checks.
3. Merge a pull request of a repo that is not registered with overbridge on GitHub: there is no clone to test it in.
4. A fork pull request is tested in the worktree through its remote of the base repo; add that remote if it is missing.

## Check

`overbridge ship prepare` prints an empty `blockers`.

## Go back

Unset `OVERBRIDGE_NEXT`, or install the last release before the next major with `overbridge upgrade <version>`.
