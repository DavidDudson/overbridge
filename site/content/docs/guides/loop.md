+++
title = "The work loop"
weight = 1
+++

`/loop-item` is the one entry point for a work item. `overbridge start` opens a workspace and runs it.

1. **Scope.** A scope gate checks the item is workable.
2. **Plan approval.** The agent writes a plan and stops. You approve or change it.
3. **Implement.** It works in the workspace's worktree.
4. **Self-review.** A review panel reads the diff and the agent fixes real findings.
5. **Pull request.** `ship-pr` commits, pushes and opens the PR without waiting on CI. Where local review applies, it stops for your review before the push. `--no-pr` or `loop.pr: false` opens no PR.

## While it runs

When the agent needs you, the workspace's card is marked waiting. Switch to its tab and answer. A stopped agent reads as finished only when nothing is uncommitted, stashed or unpushed and its pull requests are open or merged; otherwise the card shows `stopped · work left`.

From a workspace's shell, `overbridge status` shows its claims and `overbridge pr status` shows where its pull request stands.

From there the [watch](@/docs/concepts/watch.md) takes over.

Run tests and builds through `overbridge check <repo> -- <cmd>`. It queues checks across every workspace, runs several at once while the machine has room, and kills a run that exceeds its time limit.

## Next

[Review, approve and pick up feedback](@/docs/guides/review.md).

Reference: [check queue](@/docs/reference/manual.md#check-queue), [skills](@/docs/reference/skills.md).
