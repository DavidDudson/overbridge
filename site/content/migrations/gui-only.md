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
- Delete `tmux-conf`, `mux`, `bindings.sidebar` and `sidebar-run` from `config.yml`; `overbridge config check` names each one it finds. They are ignored, and the next major refuses `sidebar-run`.
- Stop any script that sends the `button-press` action.
- The `@explore` tab's agent is not started.
- Commands that only a person at a terminal called are refused; the window does their job or they are gone:
  - `diff` (printing, with `--stats`). `diff open`, `focus`, `panel` and `patch` stay.
  - `guard apply` and `reject`, `request ls`, `show`, `approve` and `deny`, `propose open`: decide in the window. `request grants` and `revoke` stay.
  - `priority`, `reclaim` (`reclaim resume` stays), `usage`, `sandbox`, `decorators ls`, `watch rm`, `artifacts viewer`.
  - `artifacts ls` and `view`: open artifacts from the window. `artifacts add` stays.
  - `explore sync` and `shell`. The window has no replacement yet: fetch and read the default branch with `git` in a checkout of your own. The `@explore/<repo>` checkouts are no longer updated, so apps listed from them stay at their last synced commit, and a new install has none.
  - Your own `overbridge-<name>` executables no longer run as `overbridge <name>`. Run them by their full name.

Not yet in the window:

- PR list actions on a row, open and silence for your own PRs, stack expand, refresh and decorator columns ([#3206 PR list parity with the TUI PRs pane](https://github.com/DavidDudson/overbridge/issues/3206)).
- Reviewer links, ready and merge for PRs other than the lead one, button sides and forcing a button status ([#3207 top header parity with the TUI top panel](https://github.com/DavidDudson/overbridge/issues/3207)).
- A list of frozen and iceboxed workspaces ([#3208 list frozen and iceboxed workspaces in Work](https://github.com/DavidDudson/overbridge/issues/3208)).
- Starting an item by id alone, with a first prompt ([#3211 start an item by id alone, with a prompt](https://github.com/DavidDudson/overbridge/issues/3211)).
- PRs as a top-level screen ([#3159 bring back PRs as a top-level screen](https://github.com/DavidDudson/overbridge/issues/3159)).

## Check

Run `overbridge`. The window opens. `overbridge sidebar` points you back to it.

## Go back

Install the previous release and pin it. Then run `overbridge server restart` and `overbridge up`.
