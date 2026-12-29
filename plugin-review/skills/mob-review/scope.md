## Step 1: Resolve target and compute the diff scope

Optional argument: a PR number/URL, a branch name, or nothing.

**Run from inside the repo directory of the workspace that holds the work.** The panel reviews one repo's diff; a workspace spanning several repos gets one run per repo.

```sh
git fetch origin main --quiet
```

- **No arg / branch:** review the current (or named) branch vs `origin/main`.
- **Stacked PR** (`overbridge gh api 'repos/{owner}/{repo}/pulls/<pr>' --jq .base.ref` is not `main`): review vs `origin/<baseRefName>`. A base the caller named wins, PR or not. For a layer with no PR yet and no named base, use the branch below it in `gh stack view`. That ref replaces `origin/main` in every `git diff` below.
- **PR number/URL:** the branch must already be checked out through `mcp__overbridge__checkout {"repo": "<repo>", "ref": "#<n>"}`. If it isn't, read `checkout.md` first.

Compute the scope once, to disk:

```text
mcp__overbridge__review_plan {"trigger": "manual"}  # add "base": "<ref>" when the caller named a base; "trigger" is "ship-pr" when `ship-pr` called you, or "review-pr" after `checkout.md`
```

It prints JSON and writes `diff.patch`, `files.txt`, `plan.json`, `<SCRATCH>/context.md` (the PR and work item text for the panel) and (with a PR) `copilot.jsonl` to `scope.dir`, which is keyed by branch and sha, so a re-review round never reads a stale patch. `<SCRATCH>` in the other stage files means `scope.dir`. The JSON fields:

- `scope.base`: the ref every persona and `code-review` is told in place of `origin/main`: a named base, else the PR's base, else the branch below in the stack (the local branch, as it may not be pushed), else `origin/<default>`. The base branch's commits are its own PR's to review. `scope.mode` is `working-tree` for uncommitted work with no commits ahead.
- `empty`: true means no changes. Report "no changes vs <base>" and stop.
- `alreadyReviewed`: true means this session's panel already ran on this tree, or on the tree after its own fix commit. Say so and stop instead of rerunning.
- `own`: every commit on the branch is by the current git user (working-tree reviews count). Anything else is **someone else's code**. It decides whether Step 6 (`apply.md`) may apply fixes.
- `size`: `lines` changed (added plus removed) and `split`, true from 400 lines. When `split` is true, say so in the Step 5 report and propose a `gh stack` layout by concern (the `gh-stack` skill; `ship-pr`'s `split.md` when shipping). The count is the signal: file count alone is not, and a shared-lib change plus one small config edit per consumer is one change.
- `behind`, `pr`, `copilot`: read `scope-cases.md` when `behind` is present, the mode is `working-tree`, or `copilot` is above 0.
- `personas`, `skipped`, `panel`, `codeReview`: Step 2 (`panel.md`).

On a non-zero exit with a message (a `review.personas` name that matches no persona), stop and show it.

**Never print the patch body into this thread.** The orchestrator needs `scope.files` and `scope.stat`; the personas read `diff.patch` themselves. A diff pasted here is re-sent on every remaining turn.
