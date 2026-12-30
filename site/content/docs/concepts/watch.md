+++
title = "The watch"
weight = 4
+++

The watch looks after the pull requests of finished workspaces.

- Once a workspace's PR is open and everything is pushed, the watch removes the workspace after it has been idle (the root `watch.idle-minutes`, 10 by default).
- It brings the workspace back with a task when a review bot comments, a conflict appears, or CI fails.
- Each new comment on the PR, from a bot or a person, lands once in the workspace's inbox with its author, file, line and link. This covers inline comments, review summaries and conversation comments. The text is quoted and marked as data. Your own comments raise nothing, and an edit does not send a comment again. A comment does not wake or thaw a workspace; a workspace the watch removed finds it in its inbox when it comes back.
- The new comments of a PR also sit on one triage task. The agent gives each an outcome: `overbridge task triage <id> <comment> fix` adds a fix task, and `decline --note <reason>` keeps the reason. Finishing a fix task takes `--commit <sha>` and marks the comment met. `overbridge task ls` shows every comment with its outcome.
- When the PR merges, a sweep removes the workspace. The workspace stays if a repo has uncommitted changes, a stash on its branch, or a HEAD that is not the merged PR's head commit. Its card then reads `merged · unsaved work`.

`overbridge watch ls` lists watched PRs. In the window's More menu, **Pause watch** / **Resume watch** pauses or resumes one and **Wake the workspace** sends its workspace the task now.

Nothing waits on CI. Agents push, then stop; the watch wakes them if something fails.

A workspace can also wait on a PR or an issue with `overbridge wait`, such as `--until pr-merged:<pr>`. When GitHub has not found that repo for a day, because it was deleted or your access to it is gone, the workspace gets one notice in its inbox. The wait is kept, and the notice thaws nothing, so it still wakes the workspace if the repo can be read again.