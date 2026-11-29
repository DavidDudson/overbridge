---
name: merge-main
description: Bring the current branch up to date with the latest default branch (main), resolving conflicts by what both sides intended, not by picking a side. Merges by default (keeps history, one merge commit, never force-pushes); rebases (linear history, lease-guarded force-push) only when the user asks. Use when the user says "merge main", "update from main", "this branch is behind", "rebase on main", "rebase this branch", "I want linear history", or a PR shows conflicts.
requires: gh-stack
---

# Update the branch from main

> Prerequisite: the `gh-stack` skill. Run `overbridge prereqs` first; if it fails, stop and tell the user to install it.

Two modes. **Merge** is the default: it never rewrites commits, so it is safe on a branch other people build
on. **Rebase** only when the user asks for a rebase or linear history; it rewrites the branch's commits, so
do not use it on a shared branch without agreeing that first.

## Stacks first

If the branch is part of a `gh stack` (`gh stack view` shows a chain), use neither. Merging or rebasing one
layer leaves the layers above it behind or orphaned. Use:

```sh
gh stack sync       # fetch, drop merged layers, cascade-rebase the rest, retarget PRs
gh stack rebase     # rebase the whole stack on the latest default branch
gh stack push       # push every layer with a lease
```

Before any of those writes, line the lower layers up with origin. A stale local copy of a lower layer gets
force-pushed over origin and GitHub closes its PR. For each lower layer, `git fetch origin <layer>` and compare
`git rev-parse <layer> origin/<layer>`. If origin is ahead, update the local layer first.

## 1. Pre-flight

```sh
git status                      # clean tree, or finish the merge/rebase already in progress
git branch --show-current       # not the default branch
git config rerere.enabled true  # reuse a resolution if the same conflict recurs
```

Rebase only: `ls "$(git rev-parse --git-dir)"/rebase-merge "$(git rev-parse --git-dir)"/rebase-apply 2>/dev/null`
(one running: finish or abort it first), then
`git branch -f "$(git branch --show-current)-pre-rebase-backup" HEAD`, the way back if it goes wrong.

## 2. Fetch and look

Fetch the default branch on its own. A multi-ref fetch aborts if any ref is gone (a branch deleted after its
PR merged) and leaves `origin/<default>` stale without saying so.

```sh
git fetch origin <default>
git log --oneline HEAD..origin/<default>        # new there; empty means nothing to do
git log --oneline origin/<default>..HEAD        # what this branch adds
```

**Rebase only, branch built on a merged branch.** If `origin/<default>..HEAD` lists commits you did not write,
the branch was stacked on another one. If that branch has since merged (especially by squash), the default
branch holds its changes under different SHAs, and a plain rebase replays the stale originals and conflicts
on each. `<old-base-tip>` is the parent of your first own commit in that list:

```sh
git merge-base --is-ancestor <old-base-tip> origin/<default> && echo "plain rebase is fine" || echo "use --onto"
git rebase --onto origin/<default> <old-base-tip>    # after checking git log --oneline <old-base-tip>..HEAD lists exactly your commits
```

## 3. Merge or rebase

```sh
git merge origin/<default>      # merge
git rebase origin/<default>     # rebase: stops at each conflicting commit; resolve, git rebase --continue
```

Clean: go to step 5.

## 4. Resolve conflicts by intent

```sh
git status | rg -i 'unmerged|both modified|deleted by|added by'
git checkout --conflict=diff3 -- <path>         # markers with the base shown; only rewrites the file
git log --oneline $(git merge-base HEAD origin/<default>)..origin/<default> -- <path>   # what the default branch did
git diff $(git merge-base HEAD origin/<default>) HEAD -- <path>                          # what this branch did
```

Never switch branches here. Understand both sides before editing. In a merge `--ours` is this branch
and `--theirs` the default branch; **in a rebase it is the reverse** (`--ours` is the default branch, `--theirs`
your commit being replayed; `git rebase --show-current-patch` shows it). In a rebase, resolve for that commit's
intent, not the whole branch.

| Conflict | Usual resolution |
|---|---|
| Both modified | Combine both changes. If they truly clash, ask the user which behaviour wins |
| Deleted here, modified there | Keep the deletion, unless the other side added something this branch still needs: port it first |
| Deleted there, modified here | If the file moved or was replaced, apply this branch's change at the new place. If removed on purpose, ask |
| Added by both | Compare; merge into one, or keep both under distinct names |
| Lockfile or generated file | Do not hand-merge. Take the default branch's copy, then regenerate with the repo's command |
| Renamed on one side | Follow the rename and apply the other side's edit there |

Stage each file as you finish, then `rg -n '^(<<<<<<<|=======|>>>>>>>)' .` for leftover markers (rebase:
`git rebase --continue`). If a rebase turns messy or risky, `git rebase --abort` and tell the user; the backup
ref also restores the old tip.

## 5. Verify, commit, push

Run the repo's checks on what changed (`overbridge config get commands.typecheck`, `commands.test`; unset means
none), each through `overbridge check <repo> -- <command>`. Exit 124 is a time limit, 137 a CPU stall, 75 no
turn: report it, do not retry in a loop.

**Merge:** `git commit` (default message, no AI attribution), then a plain `git push`. If rejected, fetch and
merge again; never force.

**Rebase:** compare with the backup so nothing was lost:
`git range-diff origin/<default>...<branch>-pre-rebase-backup origin/<default>...HEAD`. The user asked for the
rebase, so push without asking: `git push --force-with-lease`. If rejected, fetch, read what they added and
rebase again; never a bare `--force`. Leave the backup ref and name it in the report, with
`git branch -D "<branch>-pre-rebase-backup"` as the line that removes it.

Then confirm the PR is mergeable:

```sh
gh pr view --json mergeable,mergeStateStatus --jq '"mergeable: \(.mergeable)  state: \(.mergeStateStatus)"'
```

`BLOCKED` with no conflicts is only CI or approvals gating. The push starts CI again: if the branch has a PR,
watch it as `ship-pr` step 10 does (fix what the update broke, push, watch again) and report any check that
is not green.

## Rules

- Never resolve a conflict you do not understand. Ask.
- Never take one side wholesale without reading the other.
- Never force-push in merge mode; in rebase mode only with a lease.
- Report what you resolved and how (file by file, or commit by commit), with anything unsure called out.
