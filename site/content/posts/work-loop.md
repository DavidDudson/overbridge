+++
title = "One command from ticket to pull request"
description = "/loop-item takes a work item through scope, plan, implementation, review and pull request, stopping where you decide."
date = 2026-12-27

[extra]
hero = "posts/work-loop.svg"
hero_alt = "Five steps in a row: scope, plan approval, implement, self-review, pull request."
docs = "docs/guides/loop.md"
+++

## What you get

- A scope check before any code, so a vague or oversized item comes back to you early.
- A plan you approve or change.
- A review panel that reads the diff before the pull request opens.

## How to start

```sh
overbridge start <repo> <id>
```

It opens a workspace for the item and runs `/loop-item` there. Add `--no-pr` to the skill to stop before the pull request.
