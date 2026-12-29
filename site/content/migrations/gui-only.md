+++
title = "The window is the only interface"
description = "overbridge is used through the desktop window: tmux is neither needed nor started, and the terminal panes are gone."
weight = 2

[extra]
release = "next major"
+++

## Who is affected

You use overbridge in tmux, over SSH, or on a machine with no desktop. SSH and headless use are not supported.

## Steps

Install the window (`ob-gui`, which `overbridge upgrade` delivers) and check that `overbridge gui` opens it. Close the running tmux session, and run `overbridge server restart` so the server sees the change. Then:

- Start with `overbridge` or `overbridge up`. Both start your agents on the server and open the window. `up --fresh` is refused.
- Use the window for what the terminal panes did. `sidebar`, `top`, `worklist`, `prs`, `reviews`, `perf`, `requests`, `explore`, `turns`, `layout`, `widths`, `keys`, `claude`, `top press`, `artifacts viewer` and the diff and review panes are removed. Their names are refused with a pointer to the window.
- `[gui] enabled` and `[gui] default` in `repos.toml` are ignored.
- Delete any `sidebar-run` section from `config.yml`. Stop any script that sends the `button-press` action.
- The `@explore` tab's agent is not started.

Not yet available without tmux, even when it is installed:

- `block` and `icebox --wait-inbox` are refused, since nothing would wake a paused agent. Armada items that are blocked keep their agent running.
- The watch opens no review environments.

## Check

Run `overbridge`. The window opens. `overbridge sidebar` points you back to it.

## Go back

Install the previous release and pin it. Then run `overbridge server restart` and `overbridge up`.
