---
name: ship-pr
description: 'Commit, run the panel, push and open or update the PR (single, stacked or split). Use for "ship it", "open a PR", "split this into a stack".'
requires: gh-stack
---

# Ship a PR from a workspace

> Prerequisites: the `gh-stack` skill. Call `mcp__overbridge__prereqs {}` first; if it fails, stop and tell the user to install it.
>
> You also need the `overbridge-review` plugin for `mob-review`, unless `mcp__overbridge__config_get {"key": "review.ship-pr"}` (run from the repo directory) prints `false`. If it is missing, stop and tell the user to install it or set `review.ship-pr: false` in `overbridge.yml`.

Run everything from the repo directory on the claimed branch. Discard file changes with `git restore <path>`.

## Extensions

Before the first step, call `mcp__overbridge__skill_begin {"skill": "ship-pr", "phase": "commit,screenshots,pr-body,post-pr,prose"}` once (it also checks prereqs and returns the workspace, claims and config). At each step marked `ext: <phase>`, follow `ext.<phase>` from its JSON (left out when empty) as well as this skill; the extension wins a conflict. If `ok` is false, report `error` and stop; run `next` only to show the cause.

## Run to completion

Invoking this skill approves committing, pushing, opening the PR (draft or ready, as `prOpen` says) and handing it to the watch (steps 10-11). Do steps 1 to 12 in one run; the only stops are an unmet item in the pre-push report (step 3) and the local review before the push (below). Don't ask whether to push, submit or write the descriptions. Don't end on a list of what is not done: do it, or say in the final summary why a step was skipped.

`localReview` and `own` come from `mcp__overbridge__ship_prepare` (step 1, read once). `own` is true when the viewer is `ADMIN` (an owner or org admin).

- `localReview` false: run without asking, public or private. Never stop for a review.
- `localReview` true, `pr` null, and the user neither asked you to ship (or invoked this skill) nor approved the local review: run steps 1 to 5c and step 4a's commit of approved proposals, so the work is committed and the panel has seen it, then push nothing. Call `local_review_ready` and end the turn. A `loop-item` run without `--pr`, or your own decision to ship, is not the user asking. With `pr` set, carry on: the push updates it.
- `localReview` true, the user asked or approved, and `own` false: the PR is visible to the repo's owners. Before pushing, ask once with the `AskUserQuestion` tool, showing the title and the one-line body summary.

Every "ask" below goes through `AskUserQuestion`. It applies only then, or when the input is genuinely ambiguous (no way to infer a branch name, a diverged lower branch).

## Arguments

- **A base**: a stacked PR. Examples are "stack this on X", "on top of #123" and "restack onto X"; X is a branch, a PR number or a PR URL. Read `stacked.md` first.
- **"Split this"**, or an oversized branch that the stack policy says must split: read `split.md`.

## 1. Check state

```text
mcp__overbridge__ship_prepare {}
```

One JSON blob for steps 1 and 2:
- `branch`, `detached`, `onDefault`, `defaultBranch`, `claimed`.
- `stack` (the local gh stack's layers, bottom first, or null) and `stackBase`.
- `baseBranch`: present when the branch was cut from another branch. Use `origin/<baseBranch>` wherever a step names the default branch as the base (commits ahead, checks, review, the changed-checks gate), and open and keep the PR against it (`mcp__overbridge__gh_pr_create {"base": "<baseBranch>"}`).
- `permission`, `own` and `localReview`.
- `item` (`{id,title,url}` or null).
- `ahead`: the commits since the base (the stack base for a layer, else `origin/<default>`).
- `dirty`.
- `pr` (`{number,url,isDraft,baseRefName}` or null).
- `reviewShipPr`.
- `approvals`: which of `agent-files`, `readmes`, `docs`, `comments` the user must approve, through `propose-changes`.
- `commitSubject` (present only when set) and `attribution` (present only when `false`): read "Commit style" below.
- `closeFully` (`{on, reason}`): when `on`, the PR closes its item and each unmet item becomes a follow-up ticket; read "Close fully" below.
- `prOpen`: how a new PR opens, `draft`, `ready` or `ready-on-green` (step 9 and `stacked.md`).
- `watch` (steps 10-11).
- `preCommit` (step 5a): absent when commits run the repo's pre-commit hook.
- `errors`: reads that failed. When it is not empty, `pr`, `dirty` or `own` may be wrong, so retry or say so rather than acting on them.

Confirm `claimed` is true (not `detached`, not `onDefault`). On the default branch or detached, ask for a branch name and call `mcp__overbridge__checkout {"repo": "<repo>", "ref": "<branch>"}`; uncommitted changes carry over. If `stack` is set, or the branch was cut from another feature branch with its own open PR, this is a stacked PR. It must target its stack base, not the default branch (say so if the user did not ask for a stack). Read `stacked.md`.

**Stack policy.** `mcp__overbridge__stack_policy` prints the repo's `stack` rules. Add `--layers <branch>:<lines>:<files>[:independent],...` (sizes from `mcp__overbridge__review_plan`) for the `plan` and `steps` to build. They say what stays one PR with commits and what merges into a neighbour. They also say what must split, and which layers are siblings on the default branch. Never pick sizes or depth yourself. Style `branch`: plain branches, each PR based on the layer below, no `gh stack`. Style `none`: one PR per branch on the default branch, merging it in on conflict. A `plan.refused` or exit 1 is a stop: say why.

## 2. Gather context

Read what changed:

```sh
git diff && git diff --cached
```

With `item` set, read it for the PR's acceptance criteria and links. `mcp__overbridge__item_view {"id": "<id>"}` gives `{id,title,url}`. The body and comments come from the provider's CLI, picked by `mcp__overbridge__config_get {"key": "project-management.name"}`:

- `github`: `overbridge gh issues <id> --body --comments`
- `jira`: `jira issue view <id> --comments 20`

Note other items the commits or diff mention (`TODO(<id>)`). A null `item` means no closing line.

Record the work on the task list (`../workspace/tasks.md`, from this skill's folder). Unless a `loop-item` run already did, add each of the item's acceptance criteria that `mcp__overbridge__task_ls` does not list. Use `mcp__overbridge__task_add {"title": "<item id> <letter>: <criterion>", "kind": "ac"}`.

## 3. Check the change

Read `check.md` now. Every run.

## 4. Commit

`ext: commit` (the commit message convention).

If there are uncommitted changes:

- Stage explicit file names, not `git add -A`; leave out secrets, build output and captured receipts.
- Draft the message in the repo's convention ("Commit style" below; else its `CLAUDE.md`, or Conventional Commits by default). Keep the subject ≤ 50 chars (the guard refuses over 72). In the body, explain why, and add `Refs <id>` when there is an item. End it with the session's attribution lines, if any.
- Commit without asking (when `localReview` is true, `own` is false and the user asked to ship or approved the local review, show the message, PR title and one-line body summary in one question first). Use a HEREDOC (with `commitSubject` set, the `-m` form under "Commit style"). If a pre-commit hook fails, fix the cause and make a **new** commit; never amend. When `preCommit` is set, your commits skip that hook, step 5a runs its tools, and the push runs them again only if the commit changed.

All changes already committed: skip.

### Commit style

These settings win over the repo's convention, the session's attribution guidance and the rules below. They apply to every commit and PR this run writes.

- `commitSubject`: fill it for each commit subject and the PR title. `{type}` and `{scope}` are the Conventional Commits ones, `{summary}` is yours, and `{id}` is the item of the branch or stack layer you are on (`item.id` from `ship_prepare` run there; on a split, the slice's own item). Leave an empty placeholder out with the punctuation around it. The length limit applies to the filled subject, so shorten the summary, never the id.
- Pass a filled subject with `git commit -m`, one single-quoted `-m` for the subject and one for the body, so nothing expands and the guard checks its length. Write an apostrophe inside it as `'\''`.
- A subject that holds the `{id}` needs no `Refs <id>` line in the commit body. A closing keyword (`Closes #<id>`) stays, as does the `Refs` line a PR body needs for a slice or an item left open.
- `attribution: false`: add no attribution line (`Co-Authored-By`, `Generated with` or the like) to any commit or PR body, and remove one a template or draft carries.

## 4a. Propose changes

Changes of a kind `agent.approvals` marks reach the branch only through the user's approval, via the `propose-changes` skill. `propose_review` shows each in the workspace's diff pane: `y` approve, `n` deny, `c` change, `e` edit. Run it after the checks and the commit and **before** the review panel.

- When `approvals.comments` is `true` (step 1's `mcp__overbridge__ship_prepare`), run `propose-changes` in comments mode first (`comments.md`): it submits the comments worth keeping with `propose_add_comments`.
- Submit with `propose_add` any other change of a marked kind this PR still needs. Make a change of an unmarked kind (by default a README line, a `CLAUDE.md` rule, a skill edit) directly and commit it before the panel. Code is not proposed.
- With open proposals (`propose_status`), call `propose_review` and carry on as `propose-changes` says until `done`. With none, skip the step with no change.
- `propose_review` can come back `closed` or `timedOut` (no one at the pane: a watch-started or unattended run). Then do not wait again and do not apply the changes. Leave them proposed, push the rest, and say in the summary which proposals are still open.

Approved changes are an uncommitted edit, so the panel (which reviews committed work) does not see them. Once the panel is done and before the push (step 6), commit the files `propose_review` listed in `commit` as their own commit, then `propose_clear`. If every proposal was denied, there is nothing to commit.

## 5. Review panel

Read `review.md` now. Every run unless `review.ship-pr` is `false`.

## 5a. Pre-commit tools

Only when `preCommit` is set (step 1). After the panel's fixes and step 4a's comments are committed, right before the push, run `overbridge check <repo> --pre-commit`. It runs the repo's pre-commit tools over every file the branch changed. If it fails, fix the cause, commit, and run it again. If it changed files, commit them as their own commit (`style: apply pre-commit fixes`, or the repo's convention) and run it again. Do not push while it fails: the agent's `pre-push` hook runs the same check and stops the push. On a stack, run it on each layer with new commits, bottom first, from that layer. After a layer's fixes, run `gh stack rebase --upstack`.

## 5b. Changed-checks gate

If the repo defines `lint`, `typecheck` or `test` (an Nx repo, or `commands` in `overbridge.yml`), run `overbridge check <repo> --changed --base <the PR's base ref>`. Run it after 5a's commits, right before the push. It runs each changed project and target as its own small check, so none hits the time limit; it never runs CI-only jobs. Fix every failure (one the default branch shows too is handled as `check.md` says), commit, rerun only what failed (the summary prints the command). Exit 124 or 137 means a step was stopped, not that it passed: rerun that step alone or split it further. Skip it only when the user says so.

## 5c. Receipts

Read `receipts.md` now. Every run. Capture what the change owes and run its `--check`; a gap there is unmet.

## 6. Push

Post the pre-push report (step 3, plus any missing receipt) first. With anything still unmet, do not push.

Plain branch: `git push -u origin HEAD`. Stacked branch: call `mcp__overbridge__stack_verify {}` (`stacked.md` → Line up the lower branches) first, then `gh stack push`. If a PR already exists for the branch, pushing updated it; skip creation.

## 7. Publish receipts

After the PR exists (step 9), publish the manifest as `receipts.md` says.

## 8-9. Fill the PR body, create the PR

Read `body.md` now. Every run.

## 10-11. Hand the PR to the watch and stop

Read `feedback.md` and do only its **Copilot** and **CodeRabbit** requests. Then do step 12 and end the turn. This applies to a single PR, every layer of a stack and every PR of a split. Do not wait for CI or reviews, start `/steward` or `/ship`, or run the feedback loop.

When `watch` from step 1 is true, overbridge watches every PR this workspace owns. It removes the workspace once it idles. When a review bot comments, a conflict appears or CI fails, it brings the workspace back with a task. The task is `/pickup`, `/merge-main`, or a CI fix naming the stack layer. Say in the summary that CI and reviews are left to the watch.

When `watch` is false, nothing follows the PR: the watch is off, the repo's owner is outside `github-orgs`, or the PR is not yours. Say so in the summary. Name `/pickup` as the next step once the reviews and checks land (its `ci.md` says how to fix a failed build).

## 12. Link the item

`ext: post-pr` (what to do with the item once the PR is open).

`overbridge item close` is not for this flow, which has no merge yet. Instead:

- **GitHub**: a closing keyword (`Closes #<n>`) on the last line of the PR body closes the issue on merge. With `closeFully.on` false, add it unless the PR is one slice of a larger item (then `Refs #<n>`). With it true, add it: see "Close fully", which has the one exception.
- **Jira**: the key in the PR title or the commit body links it. Moving the ticket to review is the Jira integration's or the user's job. Offer `jira issue move <key> "<status>"` only when asked, and look up the status names first rather than guessing.

Before the final summary, apply the finish rule in `../workspace/tasks.md`. Resolve each criterion the PR meets as `done`, and leave none open that is not `blocked`.

## Close fully

Only when `closeFully.on` is true. The PR never leaves its item open: no `Refs` or `Part of` wording, and no PR that closes only part of an item. The one exception is an unattended run with unfiled drafts (step 2).

1. At step 3, list what is unfinished:
     - Acceptance criteria the diff does not meet.
     - Unticked task-list boxes on the item.
     - "follow-up" or TODO notes in the commits, review threads and item comments.
     - Slices a `SPLIT` from `scope-item` left over.

   If there are none, nothing else changes.
2. For each, draft one self-contained ticket. Give it a title, context that links the item and this PR, and the exact remaining acceptance criteria. Add the repo's labels and a "follows <item>" line. Pass the item's parent as `--parent` only when the parent's goal is unmet without the ticket. An improvement or new idea gets no parent, so the parent can finish. Show the batch with `AskUserQuestion`. File each approved one with `overbridge item create --title <t> --body-file - [--parent <p>] [--label <l>]`, the provider's own CLI behind it (GitHub or Jira). Never file without that approval. In a run nobody attends (a watch task), file nothing and never put a draft in the PR. Record each draft as a task resolved `blocked`, with the draft in `--note`, and list it in the summary. Then skip items 3-5 of this list and write `Refs <item>` in place of `Closes`, so the item stays open.
3. File before step 8, so the body can link every ticket: one `**Follow-up:**` line each (`TEMPLATE.md`).
4. Edit the item so no box is left unticked on it. Tick what the PR covers, and turn each moved box into a link to its ticket (`- [x] <criterion> (moved to #<n>)`). Resolve a moved criterion's task `skipped`, with the ticket in `--note`.
5. Close the item. GitHub: `Closes #<n>` at the end of the body. Jira: the key in the title as above; the done transition is the merge flow's `overbridge item close`.
6. An epic with open children is never closed: close the child this PR implements. On a stack only the top layer's body carries `Closes`; lower layers name the item without a closing keyword.
7. A PR closed without merge closes nothing. Name the follow-ups it filed to the user, so they keep or close them.

## Rules

The steps above own the rest (panel before push, drafts, template, the pre-push report in chat only, no waiting on CI, no `/ship`, no ask where `localReview` is false or the repo is yours, stack and split checks). Also:

- Approvals (`approvals` in step 1, or the "Approvals" section in the workspace's `CLAUDE.md`):
    - While `approvals.comments` is `true`, add no comments or commented-out code. The one exception is a TODO that carries a ticket id: `TODO(1234)`, or the tracker key, as in `TODO(ENG-123)`.
    - If a kind of docs change (`approvals.agent-files`, `readmes`, `docs`) is `true`, leave it to `propose-changes`. Not even to satisfy a reviewer. Leave existing comments unless the code they describe is deleted.
- End commits and PR bodies with the session's attribution lines only (none with `attribution: false`); never invent one. Commit with the user's git identity.
- Don't name a personal skill, agent or review tool in a PR body or title; describe outcomes, not tooling. Don't mention manual testing.
- Write the body for the reviewer, about the change, not the process. Say what changed, why and where to look, plainly and with nothing extra. Use "I" only for a judgement call. No author checklist or narrated investigation ("I first thought", "turned out to be", "worth flagging"). Don't revise a claim in place: publish the correct one and delete the wrong one. After review feedback or a red build, rewrite the affected section as though it were always correct. Cut anything that would not change a reviewer's decision (verbatim changelogs, which local check caught what, how the work went).
- Don't add or keep a spike doc, decision record, ADR, architecture note or migration note in the diff. `just lint` rejects new files under `docs/`. Put the outcome in the issue or epic and the binding rule in `.agents/rules`.
- Don't commit a captured receipt, paste an empty or `null` attachment URL into a body, or drive an SSO or MFA login yourself.
- The final summary names every check known to be failing, or says CI is left to the watch.

## PR text

`ext: prose` (rules for the text you publish).

Write the title and description of every PR you write or edit by the `writing` skill (`../writing/SKILL.md`). After the write, read the text back from the API and confirm it matches what you sent.
