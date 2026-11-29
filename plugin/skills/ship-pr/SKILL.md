---
name: ship-pr
description: Commit, run the mob-review panel and apply its fixes before anything is pushed (required; `review.ship-pr: false` turns it off), then push and open (or update) a GitHub PR from an overbridge workspace, record it against the workspace, wait for a green build, request Copilot and CodeRabbit reviews and resolve their feedback. Handles a single PR, a stacked PR (always a real gh stack) and splitting an oversized branch into a stack. Use when the user says "ship it", "open a PR", "raise a PR", "push this up", "update the PR", "stack this on X", "on top of #123", "restack this onto X", "split this into a stack", "break this PR up", or "stacked PR".
requires: gh-stack
---

# Ship a PR from a workspace

> Prerequisites: the `gh-stack` skill (run `overbridge prereqs` first; if it fails, stop and tell the user to install it) and, unless `overbridge config get review.ship-pr` (run from the repo directory) prints `false`, the `overbridge-review` plugin for `mob-review`. If the plugin is missing, stop and tell the user to install it or set `review.ship-pr: false` in `overbridge.yml`.

Commit the work, run the review panel, push, open a PR with the shared body template, get the build green and the review feedback resolved. Everything runs from the repo directory inside the workspace, on the branch the workspace has claimed.

`overbridge` owns branch changes. Never `git switch`, `git checkout <branch>` or `gh pr checkout`: the guard blocks them and they bypass the claim. To discard file changes use `git restore <path>`.

## Extensions

At each step marked `ext: <phase>`, run `overbridge ext ship-pr <phase>` before the step and follow what it prints as well as this skill; the extension wins a conflict. It prints nothing when there is none. Phases: `commit`, `screenshots`, `pr-body`, `post-pr`, `prose`.

## Run to completion

Invoking this skill is the approval to commit, push, open the PR as a draft and drive it to a green build, with no question in between. Do steps 1 to 12 in one run. The one stop is an open behavioural gap at the gap report (step 3). Never stop to ask "want me to push / submit / write the descriptions?" and never end the turn on a list of what is not done: do it, or say in the final summary why a step was skipped.

Check ownership once, at step 1:

```sh
gh repo view --json viewerPermission,isInOrganization --jq .viewerPermission    # ADMIN or MAINTAIN: yours
```

`ADMIN` (an owner or org admin) means run without asking, public or private. Anything else is someone else's repo, where a push and a PR are visible to its owners: show the title and the one-line body summary once and wait for a yes before pushing. Every "ask" below applies only then, or when the input is genuinely ambiguous (no way to infer a branch name, a diverged lower branch).

## Arguments

- **A base** ("stack this on X", "on top of #123", "restack onto X"; X is a branch, a PR number or a PR URL): a stacked PR. Read `stacked.md` first.
- **"Split this"**: read `split.md`.

## 1. Check state

```sh
overbridge status
```

Confirm the repo has a claimed branch: not detached, not the default branch. On the default branch or detached, ask for a branch name and run `overbridge checkout <repo> <branch>`; uncommitted changes carry over. If `status` shows a `stack` entry, or the branch was cut from another feature branch with its own open PR, this is a stacked PR: the PR must target its stack base, not the default branch (say so if the user did not ask for a stack). Read `stacked.md`.

## 2. Gather context

In parallel:

```sh
git status
git diff && git diff --cached
git log --oneline -10
git branch --show-current
gh repo view --json defaultBranchRef -q .defaultBranchRef.name      # <default>, the base of a normal PR
overbridge item from-branch                                          # item id the branch names; fails if none
```

`git log origin/<default>..HEAD --oneline` lists the commits already on the branch (the stack base instead of `<default>` for a stacked PR).

With an item id, read it for the PR body's acceptance criteria and links: `overbridge item view <id>` gives `{id,title,url}`; the body and comments come from the provider's CLI, picked by `overbridge config get project-management.name`:

- `github`: `gh issue view <id> --comments`
- `jira`: `jira issue view <id> --comments 20`

Note other items the commits or diff mention (`TODO(<id>)`). No item id means no AC table and no Related items.

## 3. Check the change

Read `check.md` now. Every run.

## 4. Commit

`ext: commit` (the commit message convention).

If there are uncommitted changes:

- Stage explicit file names, not `git add -A`. Never stage secrets (`.env`, credentials, tokens), build output or screenshots.
- Draft the message in the repo's convention (its `CLAUDE.md`, or Conventional Commits by default): subject ≤ 50 chars, body explains why, `Refs <id>` when there is an item. End it with the attribution lines the session's instructions specify, and add none if none are specified.
- Commit without asking (on a repo you do not own, show the message, PR title and one-line body summary in one question first). Use a HEREDOC. If a pre-commit hook fails, fix the cause and make a **new** commit; never amend.

All changes already committed: skip.

## 5. Review panel

Read `review.md` now. Every run unless `review.ship-pr` is `false`.

## 6. Push

Post the gap report (step 3) first. With a behavioural gap still open, do not push.

Plain branch: `git push -u origin HEAD`. Stacked branch: run both safety checks in `stacked.md` → Line up the lower branches first, then `gh stack push`. If a PR already exists for the branch, pushing updated it; skip creation.

## 7. Visual evidence (best-effort)

Read `visual.md` now. Only when the diff has a visual surface; otherwise skip and say why in the summary.

## 8-9. Fill the PR body, create the PR

Read `body.md` now. Every run.

## 10. Wait for a green build

Read `ci.md` now. After the push.

## 11. Request Copilot and CodeRabbit, wait, then resolve feedback

Read `feedback.md` now. A single PR goes straight here from step 10; stacks and splits come here once the manual build loop in `ci.md` is green.

## 12. Link the item

`ext: post-pr` (what to do with the item once the PR is open).

`overbridge item` has no transition command, so:

- **GitHub**: a closing keyword (`Closes #<n>`) on the last line of the PR body closes the issue on merge. Add it unless the PR is one slice of a larger item (then `Refs #<n>`).
- **Jira**: the key in the PR title or the commit body links it. Moving the ticket to review is the Jira integration's or the user's job; offer `jira issue move <key> "<status>"` only when asked, and look up the status names first rather than guessing.

## Stacked PRs and splitting

Read `stacked.md` for a stacked PR (or when step 1 finds a stack), and `split.md` to split an oversized branch. Neither is needed for a plain PR.

## Rules

The steps above own the rest (panel before push, drafts, template, gaps in chat only, green build confirmed on GitHub, `/steward` or `resolve-feedback`, no `/ship`, no ask on a repo you own, no to-do-list endings, stack and split checks). Also:

- **Verify once per push** (step 3) and **wait for CI only with `overbridge ci wait`** (step 10).
- **Attribution**: end commits and PR bodies with exactly the attribution lines the session's instructions specify; add none if none are specified, never invent one, and always commit with the user's git identity.
- **Never name a personal skill, agent or review tool in a PR body or title.** Describe outcomes, not tooling.
- **Never mention manual testing** in a PR title, body or comment.
- **Write the body for the reviewer, about the change, not the process.** Say what changed, why, where to look and what proves it, in the fewest words. No first person, no author checklist, no narrated investigation ("I first thought", "turned out to be", "worth flagging"). Never revise a claim in place: publish the correct one and delete the wrong one, and after review feedback or a red build rewrite the affected section as though it were always correct. Cut anything that would not change a reviewer's decision (verbatim changelogs, which local check caught what, how the work went).
- **Never commit a screenshot**, paste an empty or `null` attachment URL into a body, or drive an SSO or MFA login yourself.
- **The final summary names every check that is not green.**

## Humanizer pass

`ext: prose` (passes over the text you publish).

If the `humanizer` skill is installed, run it over the PR title and description of every PR you write, and publish the result rather than your draft. This applies to edits as well as new text. After the write, read the text back from the API and confirm what landed matches what you sent. Commit messages and code comments are exempt.
