---
name: ship-pr
description: Commit, run the mob-review panel and apply its fixes before anything is pushed (required; `review.ship-pr: false` turns it off), then push and open (or update) a GitHub PR from an overbridge workspace, record it against the workspace, request a Copilot review (and a first CodeRabbit review only when none exists), and either hand the PR to overbridge's watch (a single PR) or wait for a green build and resolve the feedback. Handles a single PR, a stacked PR (always a real gh stack) and splitting an oversized branch into a stack. Use when the user says "ship it", "open a PR", "raise a PR", "push this up", "update the PR", "stack this on X", "on top of #123", "restack this onto X", "split this into a stack", "break this PR up", or "stacked PR".
requires: gh-stack
---

# Ship a PR from a workspace

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

> Prerequisites: the `gh-stack` skill (run `overbridge prereqs` first; if it fails, stop and tell the user to install it) and, unless `overbridge config get review.ship-pr` (run from the repo directory) prints `false`, the `overbridge-review` plugin for `mob-review`. If the plugin is missing, stop and tell the user to install it or set `review.ship-pr: false` in `overbridge.yml`.

Commit the work, run the review panel, push, open a PR with the shared body template, get the build green and the review feedback resolved. Everything runs from the repo directory inside the workspace, on the branch the workspace has claimed.

`overbridge` owns branch changes. Never `git switch`, `git checkout <branch>` or `gh pr checkout`: the guard blocks them and they bypass the claim. To discard file changes use `git restore <path>`.

## Extensions

At each step marked `ext: <phase>`, run `overbridge skill begin ship-pr --phase commit,screenshots,pr-body,post-pr,prose` once, before the first step (it also checks prereqs and returns the workspace, claims and config). `ext.<phase>` in its JSON is that phase's text, left out when empty: follow it at the step as well as this skill; the extension wins a conflict. If `ok` is false, report `error` and stop; run `next` only to show the cause. Phases: `commit`, `screenshots`, `pr-body`, `post-pr`, `prose`.

## Run to completion

Invoking this skill is the approval to commit, push, open the PR as a draft and drive it to a green build (or hand it to the watch, steps 10-11), with no question in between. Do steps 1 to 12 in one run. The one stop is an open behavioural gap at the gap report (step 3). Never stop to ask "want me to push / submit / write the descriptions?" and never end the turn on a list of what is not done: do it, or say in the final summary why a step was skipped.

Ownership is `own` in `overbridge ship prepare` (step 1), read once:

`own` (the viewer is `ADMIN`: an owner or org admin) means run without asking, public or private. Anything else is someone else's repo, where a push and a PR are visible to its owners: ask once with the `AskUserQuestion` tool, showing the title and the one-line body summary, before pushing. Every question in this skill goes through `AskUserQuestion`, never as text at the end of a turn, and never as a statement that waits ("ready to ship once you approve", "let me know if you want the PR"): the stop hook sends those back. Every "ask" below applies only then, or when the input is genuinely ambiguous (no way to infer a branch name, a diverged lower branch).

## Arguments

- **A base** ("stack this on X", "on top of #123", "restack onto X"; X is a branch, a PR number or a PR URL): a stacked PR. Read `stacked.md` first.
- **"Split this"**: read `split.md`.

## 1. Check state

```sh
overbridge ship prepare
```

One JSON blob with everything steps 1 and 2 need: `branch`, `detached`, `onDefault`, `defaultBranch`, `claimed`, `stack` (the local gh stack's layers, bottom first, or null) and `stackBase`, `permission` and `own`, `item` (`{id,title,url}` or null), `ahead` (the commits since the base: the stack base for a layer, else `origin/<default>`), `dirty`, `pr` (`{number,url,isDraft,baseRefName}` or null), `reviewShipPr`, `zeroComments` (the workspace is in zero-comments mode: the diff and PR add no comments or README/docs edits), `watch` (steps 10-11) and `errors` (reads that failed: when it is not empty, `pr`, `dirty` or `own` may be wrong, so retry or say so rather than acting on them).

Confirm `claimed` is true: a branch, not `detached`, not `onDefault`. On the default branch or detached, ask for a branch name and run `overbridge checkout <repo> <branch>`; uncommitted changes carry over. If `stack` is set, or the branch was cut from another feature branch with its own open PR, this is a stacked PR: the PR must target its stack base, not the default branch (say so if the user did not ask for a stack). Read `stacked.md`.

## 2. Gather context

`ship prepare` already gave the branch, `ahead` commits and `item`. Read what changed:

```sh
git diff && git diff --cached
```

With `item` set, read it for the PR body's acceptance criteria and links: `overbridge item view <id>` gives `{id,title,url}`; the body and comments come from the provider's CLI, picked by `overbridge config get project-management.name`:

- `github`: `gh issue view <id> --comments`
- `jira`: `jira issue view <id> --comments 20`

Note other items the commits or diff mention (`TODO(<id>)`). A null `item` means no AC table and no Related items.

## 3. Check the change

Read `check.md` now. Every run.

## 4. Commit

`ext: commit` (the commit message convention).

If there are uncommitted changes:

- Write the message to a file in the scratch folder, then `overbridge commit --paths <files> -F <message file>`: it stages exactly those paths (never `-A`; a secret-looking path, other staged files or a path that is not a file are refused with `{ok:false, step, next}`), commits through the repo's dev shell so its hooks run, and returns `{sha, files, hooks, prepare}` (the `ship prepare` blob again). Never stage build output or screenshots.
- Draft the message in the repo's convention (its `CLAUDE.md`, or Conventional Commits by default): subject ≤ 50 chars, body explains why, `Refs <id>` when there is an item. End it with the attribution lines the session's instructions specify, and add none if none are specified.
- Commit without asking (on a repo you do not own, show the message, PR title and one-line body summary in one question first). If a pre-commit hook fails, the files stay staged: fix the cause and run `overbridge commit` again for a **new** commit; never amend.

All changes already committed: skip.

## 4a. Comment recommendation

Only when `zeroComments` is `true` (step 1's `overbridge ship prepare`); otherwise skip it, with no change. Run the `comment-recommend` skill now, after the checks and the commit and **before** the review panel. It leaves the comments the user chose as an uncommitted edit, so the panel (which reviews committed work) sees the diff without them. Commit them as their own commit once the panel is done, and before the push (step 6). With none chosen there is nothing to commit.

## 5. Review panel

Read `review.md` now. Every run unless `review.ship-pr` is `false`.

## 6. Push

Post the gap report (step 3) first. With a behavioural gap still open, do not push.

`overbridge pr ship` pushes (steps 6 to 9 are one call, see below). By hand: plain branch `git push -u origin HEAD`; stacked branch `overbridge stack verify` (`stacked.md` → Line up the lower branches), then `gh stack push`.

## 7. Visual evidence (best-effort)

Read `visual.md` now. Only when the diff has a visual surface; otherwise skip and say why in the summary.

## 8-9. Fill the PR body, create the PR

Read `body.md` now. Every run. Write the body to a file, then `overbridge pr ship --title "<title>" -F <body file>` (add `--ready` only when asked, `--base` to override; `--dry-run` lists the steps). One call pushes (a stack: `stack verify`, then `gh stack push` and `submit`), creates or edits the PR, records it, requests Copilot and CodeRabbit, reads the body back, keeps a copy for the artifacts view and returns a `pr status` snapshot, with `steps` saying what each did. It refuses a tree with no review record (step 5) unless `review.ship-pr` is `false`, and on a repo you do not own returns `{ok:false, step:"ask"}` and pushes nothing. On `ok:false`, run `next`.

## 10-11. Hand a single PR to the watch

When `watch` from step 1 is true and this is a single PR (no stack, no split): read `feedback.md` and do only its **Copilot** and **CodeRabbit** requests, then do step 12 and end the turn. Do not wait for CI, start `/steward` or run the feedback loop. overbridge watches the open PR: it removes this workspace once it idles, and brings it back with the task (`/resolve-feedback`, `/merge-main` or a CI fix) when a review bot comments, a conflict appears or CI fails. Say in the summary that CI and reviews are left to the watch.

Otherwise (`watch` false, a stack or a split) do steps 10 and 11 below.

## 10. Wait for a green build

Read `ci.md` now. After the push. Only for a stack, a split or a run the watch started; otherwise you stopped at the hand-off above.

## 11. Request Copilot and CodeRabbit, wait, then resolve feedback

Read `feedback.md` now. A single PR goes straight here from step 10; stacks and splits come here once the manual build loop in `ci.md` is green.

## 12. Link the item

`ext: post-pr` (what to do with the item once the PR is open).

`overbridge item close` closes an item once the work is done (and files what is left); it is not for the PR flow below, which has no merge yet, so:

- **GitHub**: a closing keyword (`Closes #<n>`) on the last line of the PR body closes the issue on merge. Add it unless the PR is one slice of a larger item (then `Refs #<n>`).
- **Jira**: the key in the PR title or the commit body links it. Moving the ticket to review is the Jira integration's or the user's job; offer `jira issue move <key> "<status>"` only when asked, and look up the status names first rather than guessing.

## Stacked PRs and splitting

Read `stacked.md` for a stacked PR (or when step 1 finds a stack), and `split.md` to split an oversized branch. Neither is needed for a plain PR.

## Rules

The steps above own the rest (panel before push, drafts, template, gaps in chat only, green build confirmed on GitHub, `/steward` or `resolve-feedback`, no `/ship`, no ask on a repo you own, no to-do-list endings, stack and split checks). Also:

- **Zero-comments mode.** When the workspace's `CLAUDE.md` has a "Zero-comments mode" section, or `overbridge ship prepare` prints `"zeroComments": true`, add no comments, no commented-out code and no README or docs edits; leave existing comments alone unless the code they describe is deleted. Do not add them to satisfy a reviewer either.
- **Verify once per push** (step 3) and **never wait on CI where the watch can take the PR**; where waiting is allowed (a stack, a split, a run the watch started) use only `overbridge ci wait` (step 10).
- **Attribution**: end commits and PR bodies with exactly the attribution lines the session's instructions specify; add none if none are specified, never invent one, and always commit with the user's git identity.
- **Never name a personal skill, agent or review tool in a PR body or title.** Describe outcomes, not tooling.
- **Never mention manual testing** in a PR title, body or comment.
- **Write the body for the reviewer, about the change, not the process.** Say what changed, why, where to look and what proves it, in the fewest words. No first person, no author checklist, no narrated investigation ("I first thought", "turned out to be", "worth flagging"). Never revise a claim in place: publish the correct one and delete the wrong one, and after review feedback or a red build rewrite the affected section as though it were always correct. Cut anything that would not change a reviewer's decision (verbatim changelogs, which local check caught what, how the work went).
- **Never commit a screenshot**, paste an empty or `null` attachment URL into a body, or drive an SSO or MFA login yourself.
- **The final summary names every check that is not green.**

## Humanizer pass

`ext: prose` (passes over the text you publish).

If the `humanizer` skill is installed, run it over the PR title and description of every PR you write, and publish the result rather than your draft. This applies to edits as well as new text. After the write, read the text back from the API and confirm what landed matches what you sent. Commit messages and code comments are exempt.
