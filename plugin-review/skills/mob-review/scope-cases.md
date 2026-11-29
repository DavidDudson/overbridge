# Step 1 cases

Run-conditional parts of Step 1 (`scope.md`).

**Uncommitted work.** If the branch has no commits ahead of `origin/main` but the working tree is dirty, review the working tree: drop `HEAD` from the three `git diff` commands (`git diff --merge-base origin/main` includes staged and unstaged changes) and suffix `SCRATCH` with `-wt`. Step 6 then can't make a separate fix commit; leave the fixes in the working tree and say so.

**Branch behind `main`.** A merge-base diff still carries commits that already landed on `main` by squash merge, so the panel would review code that is not this PR's change. When `git rev-list --count HEAD..origin/main` is non-zero, compare `git diff --stat --merge-base origin/main HEAD` against the diff a merge would leave: `git diff --stat origin/main $(git merge-tree --write-tree origin/main HEAD | head -1)`. If the second is clearly smaller, stop and offer to run `merge-main` first (own code, if that skill is installed; otherwise a plain merge) or tell the author (someone else's), then recompute the scope. Conflicts reported by `merge-tree` are part of the offer.

**What Copilot already said.** The panel never re-reports an issue a bot reviewer already raised on the PR. If the branch has a PR (`gh pr view --json number -q .number`; none, or uncommitted work → skip), save every Copilot comment to the scratch dir, resolved and outdated ones included:

```sh
PR=$(gh pr view --json number -q .number)
{
  gh api --paginate "repos/{owner}/{repo}/pulls/$PR/comments" \
    --jq '.[] | select(.user.login | test("copilot"; "i")) | {path, line: (.line // .original_line), body}'
  gh api --paginate "repos/{owner}/{repo}/pulls/$PR/reviews" \
    --jq '.[] | select(.user.login | test("copilot"; "i")) | select(.body != "") | {path: null, line: null, body}'
} > "$SCRATCH/copilot.jsonl"
wc -l < "$SCRATCH/copilot.jsonl"
```

Review bodies count too: Copilot lists its low-confidence comments there with a file and line instead of posting them inline. Don't print the file here; Step 4 (`aggregate.md`) reads it.
