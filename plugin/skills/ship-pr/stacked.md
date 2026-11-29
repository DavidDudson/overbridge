# Stacked PRs

`gh stack` owns the mechanics: branch chaining, base targeting, force-safe pushes and the stack relationship GitHub renders. A PR whose base field is set by hand *looks* stacked but isn't tracked, so `gh stack view`, `sync` and `rebase` cannot help it later. **Finishing with an untracked base is not done.** Check the extension first:

```sh
gh extension list | rg -q 'github/gh-stack' && echo ok || echo MISSING
```

If it is missing, tell the user to run `gh extension install github/gh-stack` (it needs their GitHub auth) and stop. Do not install it silently, and do not fall back to a hand-set `--base` unless the user insists; then adopt it afterwards with `gh stack init <bottom> <top>` and `gh stack link <bottom-pr> <top-pr>`.

Use the `gh-stack` skill for the exact non-interactive flags, the rebase and conflict flow, and merging. This section adds what overbridge needs.

**A claim covers the whole stack.** `overbridge checkout <repo> '#<pr>'` pulls an existing stack and claims every layer. Never `gh stack checkout` or `gh stack trunk`: both are blocked. Run `overbridge pr <repo>` after submitting and after moving between layers. A branch or PR claimed by another workspace cannot be taken: if `overbridge checkout` refuses, stop and tell the user. A workspace opened with `overbridge start <repo> --stack <id>...` already holds a local stack with one empty-diff layer per item (bottom first): fill each layer in order and `gh stack up` to the next, rather than `gh stack add`.

**Every layer of a stack lives in this workspace.** Never suggest a new workspace, tab or `overbridge start` for another layer: add it with `gh stack add` (or `gh stack up` when it exists) and carry on here. When a stack's base branch is claimed by another workspace, that workspace owns the lower layers: stop and tell the user which one.

"Base" below means the branch the PR targets, **not the default branch**. Resolve a PR number or URL to a branch first:

```sh
BASE_BRANCH=$(gh pr view <number|url> --json headRefName --jq .headRefName)
```

## Pick the shape

- **A. The work already has its own branch and usually a PR** ("stack my PR on X", "restack onto X"). Do not create a branch; adopt what exists.
  ```sh
  # 1. Put the head's own commits on top of the base. If the base was squash-merged or rewritten, a plain rebase
  #    replays commits already in it as duplicates, so replay only your own:
  git rebase --onto "$BASE_BRANCH" <sha-the-head-branched-from>
  # 2. Track the chain locally, bottom to top (run the lower-branch check below first).
  gh stack init "$BASE_BRANCH" "<head-branch>"
  # 3. Establish it on GitHub: link takes PR numbers or URLs bottom to top and reuses the open PRs.
  gh stack link <base-pr> <head-pr>
  gh stack view
  ```
  The commits and PRs exist already, so skip commit, template and create. Run the panel on each layer, bottom first, restacking after fixes (step 5), push (`gh stack push`), then do the build and review steps. Re-run the checks on each layer: the base moved under them. Update a PR body only where it is now wrong. GitHub renders the stack itself, so a hand-written "stacked on #X" note duplicates it and goes stale.
- **B. The changes are not on their own branch yet.** The claimed branch the work sits on becomes the base, and a new head branch holds the changes.
  1. `BASE_BRANCH=$(git branch --show-current)`. If it is the default branch, this is not a stacked PR: say so and carry on with a normal PR (or confirm which branch they want as the base). The base must exist on origin (`git ls-remote --exit-code --heads origin "$BASE_BRANCH"`), since a stacked PR cannot target a branch that isn't on the remote. If it is not there, run the panel on it (step 5) first, then push it.
  2. Name the head branch in the repo's convention (`<type>/<id>-<slug>`); ask when you cannot infer one, offering `<BASE_BRANCH>-followup`. Create it with `gh stack add "<head-branch>"`, which chains it on the current base and carries uncommitted changes across. If the base isn't in a stack yet, `gh stack link <its PR url|number>` adopts it first. Then `overbridge pr <repo>` records the new layer.
  3. Never commit the stacked changes onto the base itself: that yields an empty-diff PR.

## Line up the lower branches with origin before any `gh stack` write

`gh stack init` and `gh stack link` adopt each local branch as it stands, and `gh stack push` force-pushes every branch. If a local copy of a lower branch is behind origin, the push overwrites the real branch with the stale one, and GitHub sees a PR with no commits and closes it. Before `init`, `link`, `add`, `push` or `submit`, fetch and line up every branch **below** the head, bottom first:

```sh
git fetch origin
for b in <bottom-branch> <next-branch-up>; do   # every layer below the head, bottom first
  git rev-parse -q --verify "origin/$b" >/dev/null || continue   # not on origin yet: nothing to lose
  if ! git show-ref -q --verify "refs/heads/$b"; then
    git branch "$b" "origin/$b"                                   # no local copy: take origin's
  elif git merge-base --is-ancestor "$b" "origin/$b"; then
    git branch -f "$b" "origin/$b"                                # behind or equal: move it to origin
  elif ! git merge-base --is-ancestor "origin/$b" "$b"; then
    echo "STOP: $b and origin/$b have diverged"; break            # ask the user which side is right
  fi                                                              # ahead: unpushed local work, keep it
done
```

Leave the head out: after `git rebase --onto` it differs from origin on purpose. A lower branch another workspace holds is not yours to move: `git branch -f` on a branch checked out elsewhere fails, which is the right outcome; stop and tell the user.

Then, right before `gh stack push`, confirm the push drops nothing from origin on any lower branch. This compares patches, not commit ids, so a branch that `gh stack rebase` or `sync` rewrote still passes:

```sh
for b in <every branch below the head>; do
  n=$(git cherry "$b" "origin/$b" 2>/dev/null | grep -c '^+')   # origin commits with no equal patch in $b
  [ "$n" -eq 0 ] || { echo "STOP: pushing $b would drop $n commits from origin/$b"; break; }
done
```

If either check prints `STOP`, don't push. Show the user what it found. A lower branch already overwritten has its old head in `git reflog show origin/<branch>`; restoring it needs `git push --force-with-lease=<branch>:<bad-sha> origin <good-sha>:refs/heads/<branch>`, then `git branch -f <branch> <good-sha>` and `gh pr reopen <pr>`. Ask before running any of it.

## What differs from a normal PR

- **Submit** with `gh stack submit --auto` (no confirmation needed on a repo you own): it pushes every layer, opens or updates one PR per layer with the right base chaining, and injects the navigation table. The PR must end up a **draft** based on `$BASE_BRANCH`; if it opened ready, `gh pr ready --undo <pr>`. `gh stack view` must show the chain `<default> ← base ← head`; a PR with only a base field is not done.
- **Scope every section to this layer.** The change items, AC table and Testing block cover only `git diff "$BASE_BRANCH"...HEAD`. An AC delivered by another layer gets a row `Delivered in <PR link>`, not a claim or a drop. A planned test condition proven in another layer counts as covered here.
- **Related items** includes the base PR's item when it differs, labelled **Stacked on**.
- **Screenshots**: the "before" is the stack base (`origin/$BASE_BRANCH`), never the default branch, which would credit this PR with the layers below it. Screenshot the layer that owns the visual change; a layer that only moves code gets a written reason, not a duplicate image.
- **Counterpart-PR links** go above the stack navigation table, and only the layer carrying the change needs one.
- **Merge conflicts or behind-base**: `gh stack sync` (fetches, rebases the whole stack onto its bases, updates PR targets; never orphans upper branches), then `gh stack push`. Never plain-`git rebase` one mid-stack branch.
- **When the base's PR merges**, GitHub retargets this one to the default branch. A squash-merged base means its commits are not ancestors of the default branch, so `gh stack sync` (or `git rebase --onto origin/<default> <old-base-head>`) drops that layer cleanly, where a plain rebase replays it as duplicates. Tell the user the stack collapses on merge.
- **Rebase the whole stack onto the latest default branch** with `gh stack rebase`. `merge-main` is for a single branch only: on a stack, do not use it.
- Drive the layers **bottom PR first**: it is the one that can merge. Each layer still needs its own mob-review before its push, its own green build and its own Copilot and CodeRabbit review and resolution.
