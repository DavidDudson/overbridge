+++
title = "The work loop"
weight = 1
+++

`/loop-item` is the one entry point for a work item. `overbridge start` opens a workspace and runs it.

1. **Scope.** A scope gate checks the item is workable.
2. **Plan approval.** The agent writes a plan and stops. You approve or change it.
3. **Implement.** It works in the workspace's worktree.
4. **Self-review.** A review panel reads the diff and the agent fixes real findings.
5. **Pull request and green build.** `ship-pr` commits, pushes, opens the PR and reads CI. `--no-pr` or `loop.pr: false` stops before this step.

From there the [watch](@/docs/concepts/watch.md) takes over.

Run tests and builds through `overbridge check <repo> -- <cmd>`. It queues checks across every workspace, runs several at once while the machine has room, and kills a run that exceeds its time limit.
