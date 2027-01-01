+++
title = "First workspace"
weight = 2
+++

[Install overbridge](@/hangar.md) first. Then create a root, register a repo and start an item.

```sh
overbridge init                          # creates ~/workspaces (or $OVERBRIDGE_ROOT)
overbridge repo add app git@github.com:you/app.git
overbridge up                            # start the agents and open the window
overbridge start app 12                  # workspace gh-app-12 on issue 12
```

`overbridge start` opens the item's own workspace and an agent that runs the plan-then-implement loop. A Jira item gives a workspace named for its key, such as `ENG-123`. Set `project-management.workspace: "{title}"` to name it for the ticket title instead, which is the default from the next major release. With no item yet, use `--task <name> --prompt '…'`.

The window has [the orchestrator](@/docs/concepts/orchestrator.md) on `F1`. Press `?` for every key.

## Next

[Run the item to a pull request](@/docs/guides/loop.md).

Reference: [starting workspaces](@/docs/reference/manual.md#starting-workspaces), [CLI](@/docs/reference/cli.md), [workspaces and claims](@/docs/concepts/workspaces.md).
