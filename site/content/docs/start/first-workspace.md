+++
title = "First workspace"
weight = 2
+++

Install overbridge first: see the [Hangar](@/hangar.md).

```sh
overbridge init                          # creates ~/workspaces (or $OVERBRIDGE_ROOT)
overbridge repo add app git@github.com:you/app.git
overbridge new scratch -r app            # an empty workspace, so there is a session to open
overbridge up                            # the tmux session over your workspaces
overbridge start app 12                  # workspace gh-app-12 on issue 12, in a new tab
```

`overbridge start` opens the item's own workspace and a tab that runs the plan-then-implement loop. A Jira item gives a workspace named for its key, such as `ENG-123`. With no item yet, use `--task <name> --prompt '…'`.

`overbridge up --fresh` rebuilds the session and kills running panes. Plain `overbridge up` attaches.

## Finishing

- **Cleanup.** A workspace whose PR is open and has nothing uncommitted or unpushed shows a Cleanup button. Press it twice within five seconds.
- **Ending a session.** Exiting a workspace's Claude on purpose (`/exit` or Ctrl-D) removes the workspace the same way. If work is unsaved it stays, marked `ended · unsaved work`.
- **Merge.** When a single-claim workspace's PR merges, the workspace is removed without a key press.

See [the watch](@/docs/concepts/watch.md).
