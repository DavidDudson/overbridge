---
name: workspace
description: Work inside an overbridge workspace — check which workspace/branch/PR you are on, switch to a branch, pick up a PR, or release a branch. Use when the session is bound to an overbridge workspace ($OVERBRIDGE_NAME set or cwd under ~/workspaces/<ws>) and the user says "work on branch X", "pick up PR #N", "start a feature", "what am I on", "switch branch", or "free this branch".
requires: gh-stack
---

# Working in an overbridge workspace

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

> Prerequisite: the `gh-stack` skill. Run `overbridge prereqs` first; if it fails, stop and tell the user to install it.

Sessions launched by `overbridge` are bound to one workspace (`$OVERBRIDGE_NAME`). An `overbridge guard`
PreToolUse hook enforces this; treat a guard block as a hard rule, never work around it.

## Orient first

```sh
overbridge whoami          # workspace name
overbridge status          # repos in this workspace: claimed branch, PR, actual head, dirty, `from <branch>` after a re-bind
overbridge status --all    # every workspace (read-only view of other claims)
```

Each subdirectory of the workspace is a git worktree of one repo. A workspace can
start empty: `overbridge repo ls` shows registered repos, `overbridge checkout <repo> <branch>`
adds the repo to this workspace on first use, and `overbridge repo add <name> <url>`
registers a new one (ask the user before registering).

## Repo config

Read `config.md` (this skill's folder) before reading repo config, running a repo's tools or checks, or starting an app.

## Change branch / pick up a PR

Always via `overbridge checkout`. It fetches, checks the claim, switches, and records it.

```sh
overbridge checkout <repo> <branch>     # existing local/remote branch, or new branch off origin/<default>
overbridge checkout <repo> #123         # PR by number (fork PRs land on local branch pr-123)
overbridge checkout <repo> <pr-url>
overbridge checkout <branch>            # repo omitted when the workspace has exactly one repo
```

Never use `git switch`, `git checkout <branch>`, `gh pr checkout` or `git worktree`.
Use `git restore <path>` (or `git checkout -- <path>`) to discard file changes.

Never `git rebase` or `git pull --rebase` in a shared checkout (a bare clone under `.bare/`, an `@explore` checkout or another workspace's folder), also through `git -C`, `--git-dir` or a `cd`: every worktree shares those locks, so it collides with fetches (`index.lock`, `packed-refs.lock`) and the guard refuses it. Fetch then `git merge --ff-only origin/<branch>`; rebase only inside this workspace's own worktree.

## Audited helpers

Three commands cover what the guard would otherwise block. Each acts for this workspace only and is logged.

```sh
overbridge repo unlock [repo]               # git says index.lock exists and none of your gits runs: removes that one file once it is 60 s old
overbridge scratch-tree <repo> <rev>        # a detached worktree to measure or compare a rev; prints its path. `ls`, `rm <path>`; removed with the workspace
overbridge pr reply <thread-id> --body t    # a bot's review thread on your PR (see resolve-feedback); `pr resolve <thread-id>`
```

A refusal says why (a git is running, the lock is too young, a person wrote in the thread): do not work around it; wait, or tell the user.
Never `rm` a lock by hand and never `git worktree add` for a measurement.

If `overbridge checkout` says the branch, PR or issue is **claimed by workspace X**: stop and tell
the user. Do not create a near-duplicate branch name to dodge the claim. Name branches
`<type>/<issue>-<slug>` (`feat/383-iwr`): the issue number is part of the claim, so a
second branch for the same issue is refused.

## Stacked PRs (gh stack)

Read `stacked.md` when the branch is stacked, a `gh stack` command is needed, or `overbridge checkout` lands on a stack.

## One workspace per item

Read `items.md` before starting a different item, re-binding a task workspace, or when asked about cleanup or workspace removal.

## Restart this agent with other settings

Read `restart.md` when the user asks to restart with other settings or to switch model.

## A command the guard blocks, or a root config change

Read `requests.md` when a command is blocked and you cannot do the work another way, before asking the user to run it for you, and when a guard rule keeps blocking you or the user asks for a change to the root `config.yml`.

## Branch naming

New branches: short kebab-case with a type prefix, e.g. `feat/tmux-layout`,
`fix/guard-symlinks`. Ask if the user has a ticket/issue to reference.

## Done with a branch

```sh
overbridge release <repo>   # detaches the worktree in place and frees the claim
overbridge cleanup mark --reason "<why>" [--items a,b]   # ended with no PR (split, tickets filed, spike, duplicate, blocked): recommend removal
                                                         # (`release --cleanup --reason ...` does both; a commit, push or PR clears the mark)
```

Release only when the user says the work is finished or abandoned. Uncommitted
changes stay in the worktree.
