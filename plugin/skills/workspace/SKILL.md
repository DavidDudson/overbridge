---
name: workspace
description: 'Check or change this workspace''s branch, pick up a PR or release a branch. Use for "work on branch X", "pick up PR #N", "what am I on".'
requires: gh-stack
---

# Working in an overbridge workspace

> Prerequisite: the `gh-stack` skill. Call `mcp__overbridge__prereqs {}` first; if it fails, stop and tell the user to install it.

`overbridge` binds each session it launches to one workspace (`$OVERBRIDGE_NAME`). The guard hook enforces this.

## Orient first

```text
mcp__overbridge__whoami {}             # workspace name
mcp__overbridge__status {}             # repos in this workspace: claimed branch, PR, actual head, dirty, `from <branch>` after a re-bind
mcp__overbridge__status {"all": true}  # every workspace (read-only view of other claims)
```

Each subdirectory of the workspace is a git worktree of one repo. A workspace can start empty:

- `mcp__overbridge__repo_ls` shows the registered repos.
- `mcp__overbridge__checkout {"repo": "<repo>", "ref": "<branch>"}` adds the repo to this workspace on first use.
- `mcp__overbridge__repo_add {"name": "<name>", "url": "<url>"}` registers a new repo. Ask the user first.

## Read before you act

| File in this skill's folder | Read it |
| --- | --- |
| `config.md` | before you read repo config, run a repo's tools or checks, or start an app |
| `stacked.md` | when the branch is stacked, you need a `gh stack` command, or `overbridge checkout` lands on a stack |
| `tasks.md` | before you add or resolve tasks |
| `items.md` | before you start a different item or re-bind a task workspace, or when asked about cleanup or workspace removal |
| `restart.md` | when the user asks to restart with other settings or to switch model |
| `requests.md` | when a command is blocked and you cannot do the work another way (read it before you ask the user to run it), when a guard rule keeps blocking you, or when the user asks for a change to the root `config.yml` |

## Change branch / pick up a PR

Always use `overbridge checkout`. It fetches, checks the claim, switches and records it.

```text
mcp__overbridge__checkout {"repo": "<repo>", "ref": "<branch>"}                                                            # existing local/remote branch, or new branch off origin/<default>
mcp__overbridge__checkout {"repo": "<repo>", "ref": "#123"}           # PR by number (fork PRs land on local branch pr-123)
mcp__overbridge__checkout {"repo": "<repo>", "ref": "<pr-url>"}
mcp__overbridge__checkout {"ref": "<branch>"}                                                                              # repo omitted when the workspace has exactly one repo
```

Discard file changes with `git restore <path>`.

If `overbridge checkout` says that workspace X claims the branch, PR or issue, stop and tell the user. Do not create a near-duplicate branch name to dodge the claim.

Name new branches in short kebab-case with a type prefix (`feat/saved-filters`, `fix/guard-symlinks`). Ask if the user has a ticket or issue to reference. With one, use `<type>/<issue>-<slug>` (`feat/383-iwr`): the issue number is part of the claim, so a second branch for the same issue is refused.

Do not run `git rebase` or `git pull --rebase` in a shared checkout: a bare clone under `.bare/`, an `@explore` checkout or another workspace's folder. This includes `git -C`, `--git-dir` or a `cd`. Every worktree shares those locks, so the rebase collides with fetches (`index.lock`, `packed-refs.lock`), and the guard refuses it. Fetch, then `git merge --ff-only origin/<branch>`. Rebase only inside this workspace's own worktree.

## Audited helpers

These commands cover what the guard would otherwise block. Each acts for this workspace only and is logged.

```sh
overbridge repo unlock [repo]               # git says index.lock exists and none of your gits runs: removes that one file once it is 60 s old
overbridge scratch-tree <repo> <rev>        # a detached worktree to measure or compare a rev; prints its path. `ls`, `rm <path>`; removed with the workspace
```
```text
mcp__overbridge__pr_receipts {"repo": "<repo>", "manifest": "receipts.json", "check": true}  # check, or drop "check" to publish a PR's evidence (pr-artifacts: true)
mcp__overbridge__pr_body {"check": true, "type": "fix", "body": "<body>"}     # validate a PR body against the template
mcp__overbridge__pr_request_reviews {"repo": "<repo>"}                        # repo optional; ask Copilot (once per head) and CodeRabbit (once); never POST requested_reviewers by hand
mcp__overbridge__handoff_latest {}                                            # "list": true for the last five; newest handoff and drift per repo; also handoff new, handoff picked-up
mcp__overbridge__pr_reply {"thread": "<thread-id>", "body": "t"}              # a bot's review thread on your PR (see pickup); `pr resolve <thread-id>`
```

A refusal says why (a git is running, the lock is too young, a person wrote in the thread). Do not work around it: wait, or tell the user.

## Done with a branch

```text
mcp__overbridge__release {"repo": "<repo>"}                        # detaches the worktree in place and frees the claim
mcp__overbridge__cleanup_mark {"reason": "<why>", "items": "a,b"}  # items optional; ended with no PR (split, tickets filed, spike, duplicate, blocked): recommend removal
                                                         # (`release --cleanup --reason ...` does both; a commit, push or PR clears the mark)
```

Release only when the user says the work is finished or abandoned. Uncommitted changes stay in the worktree.
