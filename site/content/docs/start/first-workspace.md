+++
title = "First workspace"
weight = 2
+++

[Install overbridge](@/hangar.md) first. Then create a root, register a repo and start an item.

```sh
overbridge init                          # creates ~/workspaces (or $OVERBRIDGE_ROOT)
overbridge repo add app git@github.com:you/app.git
overbridge new scratch -r app            # an empty workspace, so there is a session to open
overbridge up                            # the tmux session over your workspaces
overbridge start app 12                  # workspace gh-app-12 on issue 12, in a new tab
```

`overbridge start` opens the item's own workspace and a tab that runs the plan-then-implement loop. A Jira item gives a workspace named for its key, such as `ENG-123`. With no item yet, use `--task <name> --prompt '…'`.

The first tab is [the orchestrator](@/docs/concepts/orchestrator.md). Press `?` in a sidebar for every key.

## Next

[Run the item to a pull request](@/docs/guides/loop.md).

Reference: [starting workspaces](@/docs/reference/manual.md#starting-workspaces), [CLI](@/docs/reference/cli.md), [workspaces and claims](@/docs/concepts/workspaces.md).
