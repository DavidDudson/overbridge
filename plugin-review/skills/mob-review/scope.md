## Step 1: Resolve target and compute the diff scope

Accept an optional argument: a PR number/URL, a branch name, or nothing.

**Run from inside the repo directory of the workspace that holds the work.** The panel reviews one repo's diff; a workspace spanning several repos gets one run per repo. For a PR that isn't checked out here, read `checkout.md`, which claims it with `overbridge checkout` first. Never `gh pr checkout` or `git switch`: the workspace guard blocks them and they bypass the claim.

```sh
git fetch origin main --quiet
```

- **No arg / branch:** review the current (or named) branch vs `origin/main`.
- **Stacked PR** (`gh pr view --json baseRefName` is not `main`): review vs `origin/<baseRefName>`. A base the caller named wins, PR or not. For a layer with no PR yet and no named base, use the branch below it in `gh stack view`. That ref replaces `origin/main` in every `git diff` below and in what the personas and `code-review` are told.
- **PR number/URL:** the branch must already be checked out through `overbridge checkout <repo> '#<n>'`. If it isn't, read `checkout.md` first.

One command computes the scope, once, to disk:

```sh
overbridge review plan --trigger manual   # add --base <ref> when the caller named a base; --trigger ship-pr when `ship-pr` called you, or review-pr after `checkout.md`
```

`<SCRATCH>` in the other stage files means `scope.dir`. It prints JSON and writes `diff.patch`, `files.txt`, `plan.json` and (with a PR) `copilot.jsonl` to `scope.dir`, which is keyed by branch and sha, so a re-review round never reads a stale patch. Its fields:

- `scope.base`: the ref every persona and `code-review` is told in place of `origin/main`: a named base, else the PR's base, else the branch below in the stack (the local branch, as it may not be pushed), else `origin/<default>`. The base branch's commits are its own PR's to review. `scope.mode` is `working-tree` for uncommitted work with no commits ahead.
- `empty`: true means no changes. Report "no changes vs <base>" and stop.
- `alreadyReviewed`: true means this session's panel already ran on this tree, or on the tree after its own fix commit. Say so and stop instead of rerunning.
- `own`: every commit on the branch is by the current git user (working-tree reviews count). Anything else is **someone else's code**. It decides whether Step 6 (`apply.md`) may apply fixes.
- `size`: `lines` changed (added plus removed) and `split`, true from 400 lines. When `split` is true, say so in the Step 5 report and propose a `gh stack` layout by concern (the `gh-stack` skill; `ship-pr`'s `split.md` when shipping). The count is the signal: file count alone is not, and a shared-lib change plus one small config edit per consumer is one change.
- `behind`, `pr`, `copilot`: read `scope-cases.md` when `behind` is present, the mode is `working-tree`, or `copilot` is above 0.
- `personas`, `skipped`, `panel`, `codeReview`: Step 2 (`panel.md`).

A non-zero exit with a message (a `review.personas` name that matches no persona) is a stop: show it.

**Never print the patch body into this thread.** The orchestrator needs `scope.files` and `scope.stat`; the personas read `diff.patch` themselves. A diff pasted here is re-sent on every remaining turn.
