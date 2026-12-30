---
name: merge-main
description: 'Bring the branch up to date with main (merge or rebase, per sync.strategy). Use for "merge main", "this branch is behind", "rebase on main".'
requires: gh-stack
---

# Update the branch from main

> Prerequisite: the `gh-stack` skill. Call `mcp__overbridge__prereqs {}` first; if it fails, stop and tell the user to install it.

Sync when the user asks, the branch conflicts with the default branch, the branch needs a change that landed there, or GitHub blocks the merge until it is up to date (merge state `BEHIND`). Being behind alone is not a reason: say so and stop.

There are two modes, picked by `sync.strategy` in `overbridge.yml` (`mcp__overbridge__config_get {"key": "sync.strategy"}`; unset means `merge`). `sync-main` follows it; pass `--merge` or `--rebase` only when the user asks for the other one.

- **Merge** never rewrites commits, so it is safe on a branch other people build on.
- **Rebase** rewrites commits.

Before you rebase a shared branch, agree it first. Rebase only inside this workspace's own worktree (that is where `sync-main --rebase` runs). The guard refuses `git rebase` and `git pull --rebase` in a shared checkout (a bare clone, `@explore`, another workspace). There they collide with fetches on the same locks.

## Stacks first

If the branch is part of a `gh stack` (`gh stack view` shows a chain), use neither. Merging or rebasing one layer leaves the layers above it behind or orphaned. Use:

```sh
gh stack sync       # fetch, drop merged layers, cascade-rebase the rest, retarget PRs
gh stack rebase     # rebase the whole stack on the latest default branch
gh stack push       # push every layer with a lease
```

Before any of those writes, call `mcp__overbridge__stack_verify {"fix": true}`. A stale local copy of a lower layer gets force-pushed over origin, and GitHub closes its PR. The command lines each lower layer up with origin and stops on a divergence (`ship-pr`'s `stacked.md` has the detail).

## 1. Sync

When the branch has a PR, read its cached status first. `mcp__overbridge__pr_status` gives `base.behind`, `base.conflicts` and the conflicting `base.files`. Use `--fresh` only in these cases:
- Its `head` is not your `git rev-parse HEAD`.
- It was read before the event that brought you here.
- Something changed on the same head since (a check finished).

`base.known: false` (not measured) says nothing; carry on.

```text
mcp__overbridge__sync_main {}                # per sync.strategy, merge when unset
mcp__overbridge__sync_main {"merge": true}   # merge
mcp__overbridge__sync_main {"rebase": true}  # rebase, behind a <branch>-pre-rebase-backup ref
mcp__overbridge__sync_main {"check": true}   # the three facts only
```

Before a rebase, run `sync-main --check`. It changes no branch and reports three facts, which every run also carries. A fact it cannot read is `false`.

- `onlyMine`: every commit on the branch's copy on origin is from `git config user.email`, or there is no copy. If `false`, use `sync-main --merge`.
- `staleBase`: the branch sits on commits you did not write, up to `oldBaseTip`. See "Rebase only" below.
- `safeToForce`: `sync.strategy` is `rebase`, `onlyMine`, no stale base, and origin holds nothing the rebase does not replay.

It prints JSON and never pushes. It refuses (exit 1, `status: "refused"`, with a `reason`) on:
- A dirty tree.
- The default branch or a detached HEAD.
- A merge or rebase already in progress.
- A branch in a stack.

Otherwise it fetches the default branch on its own. (A multi-ref fetch aborts when any ref is gone, and leaves `origin/<default>` stale without saying so.) Then:

- `current`: nothing new on the default branch. Say so and stop.
- `merged` / `rebased`: done, already committed. Go to step 3.
  - `replayed` lists files that a recorded resolution settled. Do not reopen them.
- `conflict` (exit 1): it stopped at the first conflict and left it in place, with the unresolved `files` and one `conflicts` entry each. Go to step 2. A rebase stops at each conflicting commit: resolve it, then run `git rebase --continue`.

   A later stop of the same rebase carries no packet. List its files with `git diff --name-only --diff-filter=U`, find the hunks with `rg -n '^(<<<<<<<|=======|>>>>>>>)' <path>` and read the replayed commit with `git rebase --show-current-patch`.

**Rebase only, branch built on a merged branch.** `staleBase: true` means the branch was stacked on another one. If that branch has since merged (especially by squash), the default branch holds its changes under different SHAs. A plain rebase then replays the stale originals and conflicts on each. Rebase only your own commits, before any rebasing `sync-main`:

```sh
git branch -f <branch>-pre-rebase-backup              # before the rebase; stop if it fails
git log --oneline <oldBaseTip>..HEAD                  # lists exactly your commits
git rebase --onto origin/<default> <oldBaseTip>
```

This path drops commits from the branch, so it is never pushed unasked: show the range-diff and ask once (step 3).

## 2. Resolve conflicts by intent

Work from the packet. Each `conflicts` entry has:
- `code`: git's unmerged code (`UU` both modified, `AA` added by both, `UD`/`DU` deleted on one side).
- `branch` and `base`: the commit subjects that touched the file on this branch and on the default branch. They say what each side meant.
- `hunks`: the conflict blocks with the common ancestor, each headed by its line number. `truncated` means there are more.

Edit the hunks in place: read only the lines at those numbers. Read more only when `truncated`, there are no hunks, or the two subjects do not explain a hunk; then `git show <sha> -- <path>` for that one commit. Do not read whole files, diff the whole branch, or run `git checkout --conflict`: it throws away what was already resolved.

In a merge, the first block (`HEAD`) is this branch. In a rebase it is the reverse: `HEAD` is the default branch. There, resolve for the replayed commit's intent (`git rebase --show-current-patch`), not the whole branch.

| Conflict | Usual resolution |
|---|---|
| Both modified | Combine both changes. If they truly clash, ask the user which behaviour wins |
| Deleted here, modified there | Keep the deletion, unless the other side added something this branch still needs: port it first |
| Deleted there, modified here | If the file moved or was replaced, apply this branch's change at the new place. If removed on purpose, ask |
| Added by both | Compare; merge into one, or keep both under distinct names |
| Lockfile or generated file | Do not hand-merge. Take the default branch's copy, then regenerate with the repo's command |
| Renamed on one side | Follow the rename and apply the other side's edit there |

Stage each file as you finish. Then run `rg -n '^(<<<<<<<|=======|>>>>>>>)' .` to find leftover markers. In a rebase, then run `git rebase --continue`. If a rebase turns messy or risky, run `git rebase --abort` and tell the user. The backup ref also restores the old tip.

## 3. Verify, commit, push

CI runs the tests. Locally, only prove the resolution builds: after a `conflict`, run the repo's typecheck (`mcp__overbridge__config_get {"key": "commands.typecheck"}`; unset means none) scoped to the projects of the files you resolved, as one `overbridge check <repo> -- <command>`. Run a test only for behaviour you had to combine by hand. A `replayed` or `hooked` list in any result needs the same typecheck, over those files' projects too: a recorded or hook-made resolution can be wrong. A `merged` or `rebased` result with neither needs no local check.

- Exit 124 is the hard time limit: split it into smaller, tighter-scoped checks.
- Exit 137 is a CPU stall: report it, do not retry in a loop.
- On exit 75, follow `../ship-pr/check.md`.

**Merge:** run `git commit` (default message, no AI attribution), then a plain `git push`. If rejected, fetch and merge again; never force.

**Rebase:**

1. Compare with the backup so nothing was lost: `git range-diff origin/<default>...<branch>-pre-rebase-backup origin/<default>...HEAD`.
2. The rewrite changes published history. Push with `git push --force-with-lease=<branch>:<remoteTip>`, where `<remoteTip>` is the value the `sync-main` run reported (empty when it reported none), so a remote that moved since is rejected. Push without asking only when both hold; `sync.strategy: rebase` is then the agreement:
   - The `sync-main` run that rebased said `safeToForce: true`.
   - The range-diff shows nothing lost.
3. Otherwise show the range-diff result and ask the user once before that push.

- If no one can answer (a watch-started run) and a condition fails, do not push. Report the range-diff and the backup ref, and leave the push to the user.
- If the push is rejected, fetch, read what they added and rebase again. Never use a bare `--force`.
- Leave the backup ref and name it in the report. Give `git branch -D "<branch>-pre-rebase-backup"` as the line that removes it.

When `approvals.comments` is `true` (`mcp__overbridge__ship_prepare`) and resolving a conflict meant writing new lines (not just taking one side):
1. Run `propose-changes` in comments mode before the push.
2. Commit the files `propose_review` listed in `commit` as their own commit. When `mcp__overbridge__ship_prepare` prints `commitSubject` or `attribution`, `../ship-pr/SKILL.md` "Commit style" wins.
3. Run `propose_clear`.

Then confirm the PR is mergeable:

```text
mcp__overbridge__pr_context {"fresh": true}  # merge state and conflict facts for the pushed head, read live
```

`BLOCKED` with no conflicts is only CI or approvals gating. The push starts CI again: do not wait on it.

Stop once everything is pushed, and say CI is left to the watch. The watch brings the workspace back if the update broke the build (`pickup`'s `ci.md` says how to fix it then). When `mcp__overbridge__ship_prepare` prints `"watch": false`, nothing follows CI: say so, and give the user the PR's checks link instead. It prints this when the watch is off, or does not cover this repo or this PR.

## Rules

- For a check that also fails on the default branch, follow "Red on the default branch" in `../pickup/ci.md`. Do not ask the user about it.
- Ask about a conflict you do not understand.
- Don't take one side wholesale without reading the other.
- Report what you resolved and how (per file or commit), and anything unsure.
