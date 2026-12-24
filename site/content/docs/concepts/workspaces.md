+++
title = "Workspaces and claims"
weight = 1
+++

A **workspace** is a folder named for a work item, such as `gh-app-12` for issue 12 of repo `app` or `ENG-123` for a Jira ticket. It holds one git worktree per repo it uses, so one workspace can span several repos.

```text
~/workspaces/               ($OVERBRIDGE_ROOT)
  repos.toml                registry: [repos.<name>] url, default_branch?
  .bare/<repo>.git          bare clones
  .overbridge/state.json    claims, lock-protected
  <ws>/                     named for its work item
    CLAUDE.md               generated workspace rules
    .claude/settings.json   OVERBRIDGE_NAME env + guard hook
    <repo>/                 worktree
```

Each registered repo is cloned once, bare; each workspace gets its own worktree of that clone.

## Claims

Each workspace records the branch or PR it is on, per repo. A branch or PR claimed by one workspace cannot be checked out by another. A `<type>/<n>-<slug>` branch also claims issue `n`, so `feat/383-a` and `fix/383-b` cannot be worked in two workspaces.

Change branch only with `overbridge checkout <repo> <branch>` or `overbridge checkout <repo> #<pr>`. If it refuses, another workspace holds the claim.

## Stacks

With [gh-stack](https://github.github.com/gh-stack/), one claim covers the whole stack. `gh stack up`/`down`/`add` move within it, and `overbridge pr` moves the claim to the current layer.

## One workspace per item

Related work stays in one workspace. A `task/` workspace, such as a ticket writer or a spike, continues into the item it filed when `overbridge start` runs inside it. `--here` re-binds any clean workspace.
