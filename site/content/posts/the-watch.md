+++
title = "The watch looks after your pull requests"
description = "Finished workspaces are removed, and come back when a review bot comments, a conflict appears or CI fails."
date = 2026-12-26

[extra]
hero = "posts/the-watch.svg"
hero_alt = "A cycle: the pull request opens, the workspace is removed, and it returns when a check fails or a bot comments."
docs = "docs/concepts/watch.md"
+++

## What you get

- No agent sits waiting on CI.
- A failed check, a conflict or a review bot comment brings the workspace back with a task.
- A merged pull request cleans up its workspace, unless it holds unsaved work.

## How to start

Open a pull request from a workspace and push everything. `overbridge watch ls` lists what is watched. The root `watch.idle-minutes` sets how long a finished workspace stays (10 by default).
