+++
title = "The window is the only interface"
description = "On the next major, overbridge is used through the desktop window: tmux is neither needed nor started, and the terminal panes refuse to run."
weight = 2

[extra]
release = "next major"
+++

## Who is affected

You use overbridge in tmux, over SSH, or on a machine with no desktop. SSH and headless use are not supported.

## Steps

Install the window (`ob-gui`, which `overbridge upgrade` delivers) and check that `overbridge gui` opens it. Close the running tmux session, and run `overbridge server restart` so the server sees the change. Then:

- Start with `overbridge` or `overbridge up`. Both start your agents on the server and open the window. `up --fresh` is refused.
- Use the window for what the terminal panes did. `sidebar`, `top`, `worklist`, `prs`, `reviews`, `perf`, `requests`, `explore`, `turns`, `layout`, `widths`, `keys`, `claude` and the diff and review panes are refused.
- `[gui] enabled` and `[gui] default` in `repos.toml` are ignored.
- The `@explore` tab's agent is not started.
- Commands that only a person at a terminal called are refused; the window does their job or they are gone:
  - `diff` (printing, with `--stats`). `diff open`, `focus`, `panel` and `patch` stay.
  - `guard apply` and `reject`, `request ls`, `show`, `approve` and `deny`, `propose open`: decide in the window. `request grants` and `revoke` stay.
  - `priority`, `reclaim` (`reclaim resume` stays), `usage`, `sandbox`, `decorators ls`, `watch rm`, `artifacts viewer`.
  - Your own `overbridge-<name>` executables no longer run as `overbridge <name>`. Run them by their full name.

Not yet available without tmux, even when it is installed:

- `block` and `icebox --wait-inbox` are refused, since nothing would wake a paused agent. Armada items that are blocked keep their agent running.
- The watch opens no review environments.

## Check

With `OVERBRIDGE_NEXT=1`, run `overbridge`. The window opens. `overbridge sidebar` points you back to it.

## Go back

Unset `OVERBRIDGE_NEXT`, or move from a nightly build back to a stable release. Then run `overbridge server restart` and `overbridge up`.
