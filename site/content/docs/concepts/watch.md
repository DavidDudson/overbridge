+++
title = "The watch"
weight = 4
+++

The watch looks after the pull requests of finished workspaces.

- Once a workspace's PR is open and everything is pushed, the watch removes the workspace after it has been idle (the root `watch.idle-minutes`, 10 by default).
- It brings the workspace back with a task when a review bot comments, a conflict appears, or CI fails.
- When the PR merges, a sweep removes the workspace. The workspace stays if a repo has uncommitted changes, a stash on its branch, or a HEAD that is not the merged PR's head commit. Its card then reads `merged · unsaved work`.

`overbridge watch ls` lists watched PRs. In the PRs tab, `w` pauses or resumes one and `W` sends its workspace the task now.

Nothing waits on CI. Agents push, then stop; the watch wakes them if something fails.
