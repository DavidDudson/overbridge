# Checkout: a PR from any handle, then the panel

Resolve a handle for an open PR (**PR URL, PR number, work-item id, or branch name**), claim and check out its branch through `overbridge`, then run the full panel from Step 1 of `SKILL.md` (this was the `review-pr` skill).

A review environment (opened by overbridge for a review request) runs `mob-review` in its Hold mode: findings are kept for the user, never posted.

This stage does **not** resolve feedback, merge main, or touch CI.

On **someone else's** PR nothing is edited. On **your own** PR, Step 6 applies and commits the small, clear-cut findings.

With no handle, `mob-review` reviews the checked-out branch.

## Guard: only inside a workspace

Confirm this session is bound to an overbridge workspace:

```sh
echo $OVERBRIDGE_NAME
```
```text
mcp__overbridge__status {}
```

If `OVERBRIDGE_NAME` is empty, **stop**. Do not clone, check out, or `cd` anywhere. Reply that a review by handle must be run from a Claude session inside an overbridge workspace (`<root>/<ws>`), and name the current directory.

## Arguments

One handle:

- **PR URL**: matches `github.com/<owner>/<repo>/pull/<n>` → PR number is `<n>`; `<owner>/<repo>` is the repo.
- **PR number**: bare integer or `#123` → PR number directly.
- **Item id**: an issue number that isn't a PR, or a Jira-style key (`[A-Z]+-\d+`) → search PRs for it.
- **Branch name**: anything else → find the PR whose `headRefName` is that branch.

If no argument is given, ask for one before proceeding.

## Phase 1: Resolve handle → repo, branch and PR

Resolve with `gh` against an explicit repo. Take `<owner>/<repo>` from a PR URL; otherwise use the repo the session is in, and ask which repo when the session is in none and the user hasn't said. Every `gh` call takes `-R <owner>/<repo>`.

- **PR number / URL:**
  ```sh
  overbridge gh issues <n> --repo <owner>/<repo> --json --fields number,kind,title,state,url,head,base
  ```
- **Item id:**
  ```sh
  overbridge gh prs --repo <owner>/<repo> --search "<id>" --json --fields number,title,state,url,head,base
  ```
  If none, broaden with `--state all --search "<id> in:title,body"` (`overbridge gh prs` takes the same flags). A match there may be `MERGED` or `CLOSED`: report that and ask before going on, since its branch may be gone.
- **Branch name:**
  ```sh
  overbridge gh prs --repo <owner>/<repo> --head "<branch>" --json --fields number,title,state,url,head,base
  ```

Resolution rules:
- Exactly one PR → take its `headRefName`, `number`, `url`.
- Multiple → show them (title and link), ask which.
- None, but the branch exists on origin (`overbridge gh api repos/<owner>/<repo>/branches/<branch>` succeeds) → tell the user there's no PR; ask whether to check out and review the branch anyway or stop.
- Nothing found → report what was searched, stop.

Confirm the resolved repo, branch and PR back to the user.

## Phase 2: Claim and check out

1. If the repo's worktree already exists here, check for uncommitted work:
   ```sh
   git status --porcelain
   ```
   If dirty, **stop and ask** before switching. Never blow away uncommitted work.
2. Claim and switch with `overbridge`, never `gh pr checkout`, `git switch` or `git checkout <branch>` (the guard blocks them):
   ```text
   mcp__overbridge__checkout {"repo": "<repo>", "ref": "#<number>"}  # a PR, stacked or not
   mcp__overbridge__checkout {"repo": "<repo>", "ref": "<branch>"}   # a branch with no PR
   ```
   `<repo>` is the name registered in overbridge (`mcp__overbridge__repo_ls`), not `owner/repo`. If it isn't registered, ask the user before `overbridge repo add`.
3. **If `overbridge checkout` refuses** because another workspace holds the branch or PR, stop and tell the user which workspace holds it (`mcp__overbridge__status {"all": true}`). Do not work around it.
4. `cd` into `<workspace>/<repo>` and run `git fetch origin --prune`.

If you claimed someone else's branch only for the review, call `mcp__overbridge__release {"repo": "<repo>"}` when the review is done. Keep the claim when the PR is yours.

No hard reset, no merge: mob-review diffs against `origin/main` (or the stack base) itself.

## Phase 3: Run the panel

Go to Step 1 of `SKILL.md` on the checked-out branch, with the trigger `review-pr` (the plan step passes `--trigger review-pr`). It computes the diff vs `origin/main` (or a stacked PR's base branch), selects the panel from `review.personas`/`review.exclude` in the repo's `overbridge.yml` (diff-signal guards when unset), spawns the in-scope reviewers in parallel, aggregates, and reports once via `ReportFindings` plus the coverage table.

## Phase 4: Report

Add a one-line header to the mob-review report: the handle given → the repo, branch and PR it resolved to (title and link).

## Anti-patterns to avoid

- **Don't** hard-reset or merge main: leave the branch exactly as checked out. (Applying small findings on your own branch is fine; rewriting or moving history is not.)
- **Don't** resolve or reply to PR feedback: that is the `pickup` skill's job, not this one.
- **Don't** re-implement the panel: Steps 1 to 7 of `SKILL.md` run it.
- **Don't** switch branches over a dirty tree without asking.
- **Don't** bypass the claim with `gh pr checkout` or `git switch`.
