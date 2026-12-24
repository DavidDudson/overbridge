---
name: ship-pr
description: 'Commit, run the panel, push and open or update the PR (single, stacked or split). Use for "ship it", "open a PR", "split this into a stack".'
requires: gh-stack
---

# Ship a PR from a workspace

> Prerequisites: the `gh-stack` skill (run `overbridge prereqs` first; if it fails, stop and tell the user to install it) and, unless `overbridge config get review.ship-pr` (run from the repo directory) prints `false`, the `overbridge-review` plugin for `mob-review`. If the plugin is missing, stop and tell the user to install it or set `review.ship-pr: false` in `overbridge.yml`.

Commit, review, push, open a PR with the shared body template and hand it to the watch, all from the repo directory on the claimed branch. Discard file changes with `git restore <path>`.

## Extensions

At each step marked `ext: <phase>`, run `overbridge skill begin ship-pr --phase commit,receipts,pr-body,post-pr,prose` once, before the first step (it also checks prereqs and returns the workspace, claims and config). `ext.<phase>` in its JSON is that phase's text, left out when empty: follow it at the step as well as this skill; the extension wins a conflict. If `ok` is false, report `error` and stop; run `next` only to show the cause.

## Run to completion

Invoking this skill approves committing, pushing, opening the PR as a draft and handing it to the watch (steps 10-11). Do steps 1 to 12 in one run; the one stop is an open behavioural gap at the gap report (step 3). Don't ask whether to push, submit or write the descriptions, and don't end on a list of what is not done: do it, or say in the final summary why a step was skipped.

`own` in `overbridge ship prepare` (step 1, read once) is true when the viewer is `ADMIN` (an owner or org admin): run without asking, public or private. Otherwise it is someone else's repo, where a push and a PR are visible to its owners: ask once with the `AskUserQuestion` tool, showing the title and the one-line body summary, before pushing. Every "ask" below goes through `AskUserQuestion` and applies only then, or when the input is genuinely ambiguous (no way to infer a branch name, a diverged lower branch).

## Arguments

- **A base** ("stack this on X", "on top of #123", "restack onto X"; X is a branch, a PR number or a PR URL): a stacked PR. Read `stacked.md` first.
- **"Split this"**: read `split.md`.

## 1. Check state

```sh
overbridge ship prepare
```

One JSON blob for steps 1 and 2: `branch`, `detached`, `onDefault`, `defaultBranch`, `claimed`, `stack` (the local gh stack's layers, bottom first, or null) and `stackBase`, `permission` and `own`, `item` (`{id,title,url}` or null), `ahead` (the commits since the base: the stack base for a layer, else `origin/<default>`), `dirty`, `pr` (`{number,url,isDraft,baseRefName}` or null), `reviewShipPr`, `approvals` (which of `agent-files`, `readmes`, `docs`, `comments` the user must approve, through `propose-changes`), `closeFully` (`{on, reason}`: when `on`, the PR closes its item and each gap becomes a follow-up ticket; read "Close fully" below), `watch` (steps 10-11), `preCommit` (step 5a; absent when commits run the repo's pre-commit hook) and `errors` (reads that failed: when it is not empty, `pr`, `dirty` or `own` may be wrong, so retry or say so rather than acting on them).

Confirm `claimed` is true (a branch, not `detached`, not `onDefault`). On the default branch or detached, ask for a branch name and run `overbridge checkout <repo> <branch>`; uncommitted changes carry over. If `stack` is set, or the branch was cut from another feature branch with its own open PR, this is a stacked PR that must target its stack base, not the default branch (say so if the user did not ask for a stack). Read `stacked.md`.

**Stack policy.** `overbridge stack policy` prints the repo's `stack` rules. Add `--layers <branch>:<lines>:<files>[:independent],...` (sizes from `overbridge review plan`) for the `plan` and `steps` to build: they say what stays one PR with commits, what merges into a neighbour, what must split and which layers are siblings on the default branch. Never pick sizes or depth yourself. Style `branch`: plain branches, each PR based on the layer below, no `gh stack`. Style `none`: one PR per branch on the default branch, merging it in on conflict. A `plan.refused` or exit 1 is a stop: say why.

## 2. Gather context

Read what changed (`ship prepare` gave the branch, `ahead` and `item`):

```sh
git diff && git diff --cached
```

With `item` set, read it for the PR body's acceptance criteria and links: `overbridge item view <id>` gives `{id,title,url}`; the body and comments come from the provider's CLI, picked by `overbridge config get project-management.name`:

- `github`: `gh issue view <id> --comments`
- `jira`: `jira issue view <id> --comments 20`

Note other items the commits or diff mention (`TODO(<id>)`). A null `item` means no AC table or Related items.

Record the work on the task list (`../workspace/tasks.md`, from this skill's folder). A run from `loop-item` already did; otherwise add each of the item's acceptance criteria that `overbridge task ls` does not list with `overbridge task add "<item id> <letter>: <criterion>" --kind ac`.

## 3. Check the change

Read `check.md` now. Every run.

## 4. Commit

`ext: commit` (the commit message convention).

If there are uncommitted changes:

- Stage explicit file names, not `git add -A`; leave out secrets, build output and captured receipts.
- Draft the message in the repo's convention (its `CLAUDE.md`, or Conventional Commits by default): subject ≤ 50 chars (the guard refuses over 72), body explains why, `Refs <id>` when there is an item. End it with the session's attribution lines, if any.
- Commit without asking (on a repo you do not own, show the message, PR title and one-line body summary in one question first). Use a HEREDOC. If a pre-commit hook fails, fix the cause and make a **new** commit; never amend. When `preCommit` is set, your commits skip that hook, step 5a runs its tools, and the push runs them again only if the commit changed.

All changes already committed: skip.

## 4a. Propose changes

Changes of a kind `agent.approvals` marks reach the branch only through the user's approval, via the `propose-changes` skill (`propose_review` shows each in the workspace's diff pane: `y` approve, `n` deny, `c` change, `e` edit). Run it after the checks and the commit and **before** the review panel.

- When `approvals.comments` is `true` (step 1's `overbridge ship prepare`), run `propose-changes` in comments mode first (`comments.md`): it submits the comments worth keeping with `propose_add_comments`.
- Submit with `propose_add` any other change of a marked kind this PR still needs. Make a change of an unmarked kind (by default a README line, a `CLAUDE.md` rule, a skill edit) directly and commit it before the panel. Code is not proposed.
- With open proposals (`propose_status`), call `propose_review` and carry on as `propose-changes` says until `done`. With none, skip the step with no change.
- When `propose_review` comes back `closed` or `timedOut` (no one at the pane: a watch-started or unattended run), do not wait again and do not apply the changes: leave them proposed, push the rest, and say in the summary which proposals are still open.

Approved changes are an uncommitted edit, so the panel (which reviews committed work) does not see them. Once the panel is done and before the push (step 6), commit the files `propose_review` listed in `commit` as their own commit, then `propose_clear`. When every proposal was denied there is nothing to commit.

## 5. Review panel

Read `review.md` now. Every run unless `review.ship-pr` is `false`.

## 5a. Pre-commit tools

Only when `preCommit` is set (step 1). After the panel's fixes and step 4a's comments are committed, right before the push, run `overbridge check <repo> --pre-commit`. It runs the repo's pre-commit tools over every file the branch changed. If it fails, fix the cause, commit, and run it again. If it changed files, commit them as their own commit (`style: apply pre-commit fixes`, or the repo's convention) and run it again. Do not push while it fails: the agent's `pre-push` hook runs the same check and stops the push. On a stack, run it on each layer with new commits, bottom first, from that layer, and run `gh stack rebase --upstack` after a layer's fixes.

## 5b. Changed-checks gate

After 5a's commits, right before the push, when the repo defines `lint`, `typecheck` or `test` (an Nx repo, or `commands` in `overbridge.yml`), run `overbridge check <repo> --changed --base <the PR's base ref>`. It runs each changed project and target as its own small check, so none hits the time limit; it never runs CI-only jobs. Fix every failure, commit, rerun only what failed (the summary prints the command). Exit 124 or 137 means a step was stopped, not that it passed: rerun that step alone or split it further. Skip it only when the user says so.

## 5c. Receipts

Read `receipts.md` now. Every run. Capture what the change owes and run its `--check`; a gap there is a behavioural gap.

## 6. Push

Post the gap report (step 3, plus any receipt gap) first. With a behavioural gap still open, do not push.

Plain branch: `git push -u origin HEAD`. Stacked branch: run `overbridge stack verify` (`stacked.md` → Line up the lower branches) first, then `gh stack push`. If a PR already exists for the branch, pushing updated it; skip creation.

## 7. Publish receipts

After the PR exists (step 9), publish the manifest as `receipts.md` says.

## 8-9. Fill the PR body, create the PR

Read `body.md` now. Every run.

## 10-11. Hand the PR to the watch and stop

Read `feedback.md` and do only its **Copilot** and **CodeRabbit** requests, then do step 12 and end the turn, for a single PR, every layer of a stack and every PR of a split. Do not wait for CI or reviews, start `/steward` or run the feedback loop.

When `watch` from step 1 is true, overbridge watches every PR this workspace owns: it removes the workspace once it idles and brings it back with a task (`/pickup`, `/merge-main`, or a CI fix, naming the stack layer) when a review bot comments, a conflict appears or CI fails. Say in the summary that CI and reviews are left to the watch.

When `watch` is false (the watch is off, the repo's owner is outside `github-orgs`, or the PR is not yours), nothing follows the PR: say so in the summary, and name `/pickup` as the next step once the reviews and checks land (its `ci.md` says how to fix a failed build).

## 12. Link the item

`ext: post-pr` (what to do with the item once the PR is open).

`overbridge item close` is not for this flow, which has no merge yet. Instead:

- **GitHub**: a closing keyword (`Closes #<n>`) on the last line of the PR body closes the issue on merge. With `closeFully.on` false, add it unless the PR is one slice of a larger item (then `Refs #<n>`). With it true, always add it: see "Close fully".
- **Jira**: the key in the PR title or the commit body links it. Moving the ticket to review is the Jira integration's or the user's job; offer `jira issue move <key> "<status>"` only when asked, and look up the status names first rather than guessing.

Before the final summary, apply the finish rule in `../workspace/tasks.md`: resolve each criterion the PR meets as `done`, and leave none open that is not `blocked`.

## Close fully

Only when `closeFully.on` is true. The PR never leaves its item open: no `Refs` or `Part of` wording, and no PR that closes only part of an item.

1. At step 3, list the gaps: acceptance criteria the diff does not meet, unticked task-list boxes on the item, "follow-up" or TODO notes in the commits, review threads and item comments, and slices a `SPLIT` from `scope-item` left over. None: nothing else changes.
2. For each gap, draft one self-contained ticket: a title; context that links the item and this PR; the exact remaining acceptance criteria; the repo's labels; the item's parent as `--parent` when it has one, and a "follows <item>" line. Show the batch with `AskUserQuestion` and file each approved one with `overbridge item create --title <t> --body-file - [--parent <p>] [--label <l>]`, the provider's own CLI behind it (GitHub or Jira). Never file without that approval. In a run nobody attends (a watch task), file nothing: put the drafts in the PR body under "Follow-up (not filed)" and say so in the summary.
3. File before step 8, so the body can link every ticket: one `**Follow-up:**` line each (`TEMPLATE.md`).
4. Edit the item so no box is left unticked on it: tick what the PR covers, and turn each gap's box into a link to its ticket (`- [x] <criterion> (moved to #<n>)`). Resolve a moved criterion's task `skipped`, with the ticket in `--note`.
5. Close the item. GitHub: `Closes #<n>` at the end of the body. Jira: the key in the title as above; the done transition is the merge flow's `overbridge item close`.
6. An epic with open children is never closed: close the child this PR implements. On a stack only the top layer's body carries `Closes`; lower layers name the item without a closing keyword.
7. A PR closed without merge closes nothing. Name the follow-ups it filed to the user, so they keep or close them.

## Stacked PRs and splitting

Read `stacked.md` for a stacked PR (or when step 1 finds a stack), and `split.md` to split an oversized branch. Neither is needed for a plain PR.

## Rules

The steps above own the rest (panel before push, drafts, template, gaps in chat only, no waiting on CI, no `/ship`, no ask on a repo you own, stack and split checks). Also:

- Approvals (`approvals` in step 1, or the "Approvals" section in the workspace's `CLAUDE.md`): add no comments or commented-out code while `approvals.comments` is `true`, and leave a kind of docs change (`approvals.agent-files`, `readmes`, `docs`) that is `true` to `propose-changes`. Not even to satisfy a reviewer. Leave existing comments unless the code they describe is deleted.
- End commits and PR bodies with the session's attribution lines only; never invent one. Commit with the user's git identity.
- Don't name a personal skill, agent or review tool in a PR body or title; describe outcomes, not tooling. Don't mention manual testing.
- Write the body for the reviewer, about the change, not the process: what changed, why, where to look and what proves it, in the fewest words. No first person, author checklist or narrated investigation ("I first thought", "turned out to be", "worth flagging"). Don't revise a claim in place: publish the correct one and delete the wrong one, and after review feedback or a red build rewrite the affected section as though it were always correct. Cut anything that would not change a reviewer's decision (verbatim changelogs, which local check caught what, how the work went).
- Don't add or keep a spike doc, decision record, ADR, architecture note or migration note in the diff; `just lint` rejects new files under `docs/`. Put the outcome in the issue or epic and the binding rule in `.agents/rules`.
- Don't commit a captured receipt, paste an empty or `null` attachment URL into a body, or drive an SSO or MFA login yourself.
- The final summary names every check known to be failing, or says CI is left to the watch.

## Humanizer pass

`ext: prose` (passes over the text you publish).

If the `humanizer` skill is installed, run it over the title and description of every PR you write or edit, and publish the result, not your draft. After the write, read the text back from the API and confirm it matches what you sent. Commit messages and code comments are exempt.
