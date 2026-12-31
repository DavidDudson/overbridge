+++
title = "Every review finding is decided before shipping"
description = "review outcome needs a note for each fix, and an undecided finding holds back a pull request."
weight = 2

[extra]
release = "next major"
+++

Off until the next major release. Turn it on early with `OVERBRIDGE_NEXT=1`.

## Who is affected

You have scripts or skill extensions that run `overbridge review outcome --fixed`, or you open, ready or merge pull requests: `overbridge gh pr create|ready|merge`, the window's PR actions, auto-merge, ready-on-green and `gh stack submit`.

## Steps

1. Pass `--notes` with one line for every id in `--fixed`, saying how it was fixed: `--fixed a1b2c3d4 --notes '{"a1b2c3d4":"check the token first"}'`.
2. Decide every finding of the branch before shipping it: actioned, or not actioned with a reason. `needs-human` is not a decision. The window's actions and `gh pr ready|merge <number|url|branch>` read the findings of the PR's head branch from every workspace, and `findings_dispose` decides one of those from any workspace. A finding a later review rewords is listed again under a new id: dismiss the old one as a duplicate.

## Check

The `findings_ls` tool with `open` lists no finding of the branch.

## Go back

Unset `OVERBRIDGE_NEXT`, or install the last release before the next major with `overbridge upgrade <version>`.
