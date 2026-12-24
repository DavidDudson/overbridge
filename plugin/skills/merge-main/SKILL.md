---
name: merge-main
description: 'Bring the branch up to date with main (merge or rebase, per sync.strategy). Use for "merge main", "this branch is behind", "rebase on main".'
requires: gh-stack
---

# Update the branch from main

> Prerequisite: the `gh-stack` skill. Run `overbridge prereqs` first; if it fails, stop and tell the user to install it.

Sync when the user asks, the branch conflicts with the default branch, the branch needs a change that landed there, or GitHub blocks the merge until it is up to date (merge state `BEHIND`). Being behind alone is not a reason: say so and stop.

Two modes, picked by `sync.strategy` in `overbridge.yml` (`overbridge config get sync.strategy`; unset means `merge`). `sync-main` follows it; pass `--merge` or `--rebase` only when the user asks for the other one. Merge never rewrites commits, so it is safe on a branch other people build on. Rebase rewrites them: do not use it on a shared branch without agreeing that first. Rebase only inside this workspace's own worktree (that is where `sync-main --rebase` runs): the guard refuses `git rebase` and `git pull --rebase` in a shared checkout (a bare clone, `@explore`, another workspace), where they collide with fetches on the same locks.

## Stacks first

If the branch is part of a `gh stack` (`gh stack view` shows a chain), use neither: merging or rebasing one layer leaves the layers above it behind or orphaned. Use:

```sh
gh stack sync       # fetch, drop merged layers, cascade-rebase the rest, retarget PRs
gh stack rebase     # rebase the whole stack on the latest default branch
gh stack push       # push every layer with a lease
```

Before any of those writes, run `overbridge stack verify --fix`: a stale local copy of a lower layer gets force-pushed over origin and GitHub closes its PR. It lines each lower layer up with origin and stops on a divergence (`ship-pr`'s `stacked.md` has the detail).

## 1. Sync

When the branch has a PR, read its status first (cached): `overbridge pr status` gives `base.behind`, `base.conflicts` and the conflicting `base.files`. Use `--fresh` only when its `head` is not your `git rev-parse HEAD`, it was read before the event that brought you here, or something changed on the same head since (a check finished). `base.known: false` (not measured) says nothing; carry on.

```sh
overbridge sync-main              # per sync.strategy, merge when unset
overbridge sync-main --merge      # merge
overbridge sync-main --rebase     # rebase, behind a <branch>-pre-rebase-backup ref
```

Before a rebase, run `git fetch origin <branch>` and check that the branch is only yours: every commit in
`git log --format=%ae origin/<default>..origin/<branch>` is from `git config user.email`. If not, use
`sync-main --merge`. A branch with no copy on origin needs no check.

It prints JSON and never pushes. It refuses (exit 1, `status: "refused"`, with a `reason`) on a dirty tree, the default branch, a detached HEAD, a merge or rebase already in progress, and a branch in a stack. Otherwise it enables `rerere`, fetches the default branch on its own (a multi-ref fetch aborts when any ref is gone, and leaves `origin/<default>` stale without saying so) and:

- `current`: nothing new on the default branch. Say so and stop.
- `merged` / `rebased`: clean. Go to step 3.
- `conflict` (exit 1): stopped at the first conflict, left in place, with the unmerged `files`. Go to step 2. A rebase stops at each conflicting commit; resolve, `git rebase --continue`.

**Rebase only, branch built on a merged branch.** Look at `git log --oneline origin/<default>..HEAD` before the rebase. Commits you did not write mean the branch was stacked on another one; if that branch has since merged (especially by squash), the default branch holds its changes under different SHAs, and a plain rebase replays the stale originals and conflicts on each. `<old-base-tip>` is the parent of your first own commit in that list:

```sh
git merge-base --is-ancestor <old-base-tip> origin/<default> && echo "plain rebase is fine" || echo "use --onto"
git rebase --onto origin/<default> <old-base-tip>    # after checking git log --oneline <old-base-tip>..HEAD lists exactly your commits
```

Do that before a rebasing `sync-main`, which would replay them.

## 2. Resolve conflicts by intent

```sh
git status | rg -i 'unmerged|both modified|deleted by|added by'
git checkout --conflict=diff3 -- <path>         # markers with the base shown; only rewrites the file
git log --oneline $(git merge-base HEAD origin/<default>)..origin/<default> -- <path>   # what the default branch did
git diff $(git merge-base HEAD origin/<default>) HEAD -- <path>                          # what this branch did
```

Understand both sides before editing. In a merge `--ours` is this branch and `--theirs` the default branch; in a rebase it is the reverse (`--ours` is the default branch, `--theirs` your commit being replayed; `git rebase --show-current-patch` shows it). In a rebase, resolve for that commit's intent, not the whole branch.

| Conflict | Usual resolution |
|---|---|
| Both modified | Combine both changes. If they truly clash, ask the user which behaviour wins |
| Deleted here, modified there | Keep the deletion, unless the other side added something this branch still needs: port it first |
| Deleted there, modified here | If the file moved or was replaced, apply this branch's change at the new place. If removed on purpose, ask |
| Added by both | Compare; merge into one, or keep both under distinct names |
| Lockfile or generated file | Do not hand-merge. Take the default branch's copy, then regenerate with the repo's command |
| Renamed on one side | Follow the rename and apply the other side's edit there |

Stage each file as you finish, then `rg -n '^(<<<<<<<|=======|>>>>>>>)' .` for leftover markers (rebase: `git rebase --continue`). If a rebase turns messy or risky, `git rebase --abort` and tell the user; the backup ref also restores the old tip.

## 3. Verify, commit, push

Run the repo's checks on what changed (`overbridge config get commands.typecheck`, `commands.test`; unset means none), each through `overbridge check <repo> -- <command>`. Exit 124 is the hard time limit: split it into smaller, tighter-scoped checks. Exit 137 is a CPU stall and 75 no turn: report it, do not retry in a loop.

**Merge:** `git commit` (default message, no AI attribution), then a plain `git push`. If rejected, fetch and merge again; never force.

**Rebase:** compare with the backup so nothing was lost:
`git range-diff origin/<default>...<branch>-pre-rebase-backup origin/<default>...HEAD`. The rewrite changes
published history. When `sync.strategy` is `rebase`, the branch is only yours (step 1), the range-diff shows nothing
lost and `git merge-base --is-ancestor origin/<branch> <branch>-pre-rebase-backup` passes (origin holds nothing you
did not replay), that setting is the agreement: `git push --force-with-lease`. Otherwise show the range-diff result and ask the user once first; with no
one to answer (a watch-started run), do not push: report the range-diff and the backup ref and leave the push to the
user. If rejected, fetch, read what they added and
rebase again; never a bare `--force`. Leave the backup ref and name it in the report, with
`git branch -D "<branch>-pre-rebase-backup"` as the line that removes it.

When `approvals.comments` is `true` (`overbridge ship prepare`) and resolving a conflict meant writing new lines (not just taking one side), run `propose-changes` in comments mode before the push and commit the files `propose_review` listed in `commit` as their own commit, then `propose_clear`.

Then confirm the PR is mergeable:

```sh
overbridge pr context --fresh     # merge state and conflict facts for the pushed head, read live
```

`BLOCKED` with no conflicts is only CI or approvals gating. The push starts CI again: do not wait on it. Stop once everything is pushed and say CI is left to the watch, which brings the workspace back if the update broke the build (`pickup`'s `ci.md` says how to fix it then). When `overbridge ship prepare` prints `"watch": false` (the watch is off, or does not cover this repo or this PR), nothing follows CI: say so, and give the user the PR's checks link instead.

## Rules

- Ask about a conflict you do not understand; don't take one side wholesale without reading the other.
- Report what you resolved and how (per file or commit), and anything unsure.
