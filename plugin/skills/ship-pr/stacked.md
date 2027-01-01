# Stacked PRs

`gh stack` owns branch chaining, base targeting, force-safe pushes and the stack relationship GitHub renders. A PR whose base is set by hand isn't tracked, so `gh stack view`, `sync` and `rebase` cannot help it later. **Finishing with an untracked base is not done.** Check the extension first:

```sh
gh extension list | rg -q 'github/gh-stack' && echo ok || echo MISSING
```

If it is missing, tell the user to run `gh extension install github/gh-stack` (it needs their GitHub auth) and stop. Do not install it silently, and do not fall back to a hand-set `--base` unless the user insists. If they do, adopt it afterwards with `gh stack init <bottom> <top>` and `gh stack link <bottom-pr> <top-pr>`.

Use the `gh-stack` skill for the non-interactive flags, the rebase and conflict flow, and merging; this file adds what overbridge needs.

**A claim covers the whole stack.** `mcp__overbridge__checkout {"repo": "<repo>", "ref": "#<pr>"}` pulls an existing stack and claims every layer. Never `gh stack checkout` or `gh stack trunk` (both blocked). Call `mcp__overbridge__pr_record {"repo": "<repo>"}` after submitting and after moving between layers. If `overbridge checkout` refuses a branch or PR claimed by another workspace, stop and tell the user. A workspace opened with `mcp__overbridge__start {"repo": "<repo>", "ids": ["<id>..."], "stack": true}` already holds a local stack with one empty-diff layer per item (bottom first). Fill each layer in order and `gh stack up` to the next, rather than `gh stack add`.

**Every layer of a stack lives in this workspace.** Never suggest a new workspace, tab or `overbridge start` for another layer. Add it with `gh stack add` (or `gh stack up` when it exists) and carry on here. When another workspace claims the stack's base branch, it owns the lower layers: stop and tell the user which one.

"Base" below is the branch the PR targets, **not the default branch**. Resolve a PR number or URL to a branch first:

```sh
BASE_BRANCH=$(overbridge gh api 'repos/{owner}/{repo}/pulls/<number>' --jq .head.ref)
```

**Policy.** `mcp__overbridge__stack_policy` sets the `style` and `max-depth`; `stack verify` stops a stack past the cap. Style `branch`: `git branch <layer> <layer below>` and `mcp__overbridge__gh_pr_create {"base": "<layer below>"}` (`draft` as `prOpen` says) replace `gh stack`. Style `none`: base every PR on the default branch.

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
  The commits and PRs exist already, so skip commit, template and create. Run the panel on each layer, bottom first, restacking after fixes (step 5). Then run step 5a on each layer when `preCommit` is set and step 5d on each layer, push (`gh stack push`), and do the build and review steps. Re-run the checks on each layer, since the base moved under them. Update a PR body only where it is now wrong, following `body.md` "Writing the body"; GitHub renders the stack itself, so a hand-written "stacked on #X" note goes stale.
- **B. The changes are not on their own branch yet.** The claimed branch the work sits on becomes the base, and a new head branch holds the changes.
  1. `BASE_BRANCH=$(git branch --show-current)`. If it is the default branch, this is not a stacked PR. Say so and carry on with a normal PR (or confirm which branch they want as the base). A stacked PR cannot target a branch that isn't on the remote, so the base must exist on origin (`git ls-remote --exit-code --heads origin "$BASE_BRANCH"`). If it is not there, run the panel on it (step 5), then push it.
  2. Name the head branch in the repo's convention (`<type>/<id>-<slug>`); ask when you cannot infer one, offering `<BASE_BRANCH>-followup`. Create it with `gh stack add "<head-branch>"`, which chains it on the current base and carries uncommitted changes across. If the base isn't in a stack yet, `gh stack link <its PR url|number>` adopts it first. Then `mcp__overbridge__pr_record {"repo": "<repo>"}` records the new layer.
  3. Never commit the stacked changes onto the base itself: that yields an empty-diff PR.

## Line up the lower branches with origin before any `gh stack` write

`gh stack init` and `gh stack link` adopt each local branch as it stands, and `gh stack push` force-pushes every branch. A local copy of a lower branch that is behind origin overwrites the real branch, and GitHub closes the PR as having no commits. Before `init`, `link`, `add`, `push` or `submit`, run, from the head's worktree:

```text
mcp__overbridge__stack_verify {"fix": true}                  # every layer below the head, from its local stack
mcp__overbridge__stack_verify {"fix": true, "below": "a,b"}  # no stack yet (before `init`/`link`): name the branches, bottom first
```

It fetches, then takes each lower branch bottom first:
  - A branch with no copy on origin is left alone.
  - No local copy is created from origin's (`create`).
  - A copy behind origin is moved to it (`fast-forward`, applied by `--fix`).
  - A copy equal to or ahead of origin is kept (unpushed work).
  - A diverged copy stops the run.

Then it checks the push drops nothing from origin on any lower branch. It compares patches, not commit ids, so a branch that `gh stack rebase` or `sync` rewrote still passes. It prints `{ok, layers:[{branch, action, applied, drops, stop?}]}` and exits 1 on any `stop`; a stop leaves the layers above it unjudged.

The head is left out: after `git rebase --onto` it differs from origin on purpose. A lower branch another workspace holds cannot be moved (`git branch -f` fails on a branch checked out elsewhere). The `stop` says so, so tell the user.

Run it again right before `gh stack push`. On a `stop`, don't push: show the user what it found. A lower branch already overwritten has its old head in `git reflog show origin/<branch>`. To restore it:
  1. `git push --force-with-lease=<branch>:<bad-sha> origin <good-sha>:refs/heads/<branch>`
  2. `git branch -f <branch> <good-sha>`
  3. `overbridge gh api -X PATCH 'repos/{owner}/{repo}/pulls/<pr>' -f state=open`

  Ask before running any of it.

## What differs from a normal PR

- **Submit** with `mcp__overbridge__gh_stack_submit {"auto": true}` (never `gh stack submit`) (no confirmation needed on a repo you own or with `localReview` false). It pushes every layer, opens or updates one PR per layer with the right base chaining, and injects the navigation table. New PRs open as `prOpen` says: for `ready`, add `--open` only when no layer has a PR yet (it also readies existing PRs); otherwise submit without it and call `mcp__overbridge__gh_pr_ready` on the new PRs only. For `ready-on-green`, put `<!-- ready-on-green -->` on its own line in each new layer's body. For `draft` or `ready-on-green`, each new PR must end up a **draft**; if it opened ready, `mcp__overbridge__gh_pr_ready {"number": "<pr>", "undo": true}`. Every PR is based on `$BASE_BRANCH`. `gh stack view` must show the chain `<default> ← base ← head`; a PR with only a base field is not done. With `commitSubject` set, then set each layer's PR title to the filled template with that layer's item id (`SKILL.md` → Commit style), with `mcp__overbridge__gh_pr_edit`.
- **Scope the body to this layer.** The bullets cover only `git diff "$BASE_BRANCH"...HEAD`; never claim what another layer delivers. A planned test condition proven in another layer counts as covered here.
- **Receipts**: one manifest per layer; the "before" is the stack base (`origin/$BASE_BRANCH`), never the default branch, which would credit this PR with the layers below it. Screenshot the layer that owns the visual change; a layer that only moves code gets a written reason, not a duplicate image.
- **Counterpart-PR links** go above the stack navigation table, on the layer carrying the change only.
- **Merge conflicts, or a change on the base the stack needs** (or merge state `BEHIND`; being behind alone is no reason): run `gh stack sync`, then `gh stack push`. The sync fetches, rebases the whole stack onto its bases and updates PR targets; it never orphans upper branches. Never plain-`git rebase` one mid-stack branch.
- **When the base's PR merges**, this one must target the default branch before it merges (GitHub retargets it only when it deletes the merged branch); merged into the dead base, its change never lands. A squash-merged base's commits are not ancestors of the default branch. So `gh stack sync` (or `git rebase --onto origin/<default> <old-base-head>`) drops that layer cleanly (after `--onto`, also `mcp__overbridge__gh_pr_edit {"base": "<default>"}`), where a plain rebase replays duplicates. Tell the user the stack collapses on merge.
- **Rebase the whole stack onto the latest default branch** with `gh stack rebase`; never `merge-main`, which is for a single branch.
- Drive the layers **bottom PR first**, the one that can merge. Each layer needs its own mob-review before its push and its own Copilot and CodeRabbit request. The watch follows every layer and wakes the workspace with the layer whose CI failed or whose review landed.
