+++
title = "The watch"
weight = 4
+++

The watch looks after the pull requests of finished workspaces.

- Once a workspace's PR is open and everything is pushed, the watch removes the workspace after it has been idle (the root `watch.idle-minutes`, 10 by default).
- It brings the workspace back with a task when a review bot comments, a conflict appears, or CI fails.
- When the PR merges, a sweep removes the workspace. The workspace stays if a repo has uncommitted changes, a stash on its branch, or a HEAD that is not the merged PR's head commit. Its card then reads `merged · unsaved work`.

`overbridge watch ls` lists watched PRs. In the window's More menu, **Pause watch** pauses or resumes one and **Wake the workspace** sends its workspace the task now.

Nothing waits on CI. Agents push, then stop; the watch wakes them if something fails.

A workspace can also wait on a PR or an issue with `overbridge wait`, or block on a PR with `overbridge block --on-pr`. When GitHub has not found that repo for a day, because it was deleted or your access to it is gone, the workspace gets one notice in its inbox. The wait or block is kept, and the notice thaws nothing, so it still wakes the workspace if the repo can be read again.