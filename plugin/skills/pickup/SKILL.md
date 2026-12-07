---
name: pickup
description: Pick up an open PR from any handle (a PR URL, PR number, work item id or branch name), claim its branch in this workspace, sync it with the remote, merge the latest default branch, resolve the review feedback, push, and leave CI to the watch. Use when the user says "pickup <thing>", "pick up this PR", "get on <branch>", "jump on 123's PR", or hands you a PR link, number, item id or branch and wants it cleaned up.
requires: gh-stack
---

# Pick up a PR

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

> Prerequisite: the `gh-stack` skill. Run `overbridge prereqs` first; if it fails, stop and tell the user to install it.

Take whatever handle the user has, resolve it to one branch and PR, make the local branch match the
remote, bring it up to date, deal with the review feedback and check CI.

For only claiming a branch or PR without the clean-up, use the `workspace` skill.

## Arguments

One handle. Detect its kind:

- **PR URL**: `github.com/<owner>/<repo>/pull/<n>`.
- **PR number**: `123` or `#123`.
- **Item id**: a key like `ENG-123`, when the repo's `project-management.name` is `jira`
  (`overbridge config get project-management.name`). Search open PRs for it. A bare number is a PR
  number, even on a Jira repo, unless the user says otherwise.
- **Branch name**: anything else.

No argument: ask for one.

## 1. Resolve to a branch and PR

The repo comes from the URL, or from the user. A bare number, id or branch needs a repo: if you cannot
tell, ask. Use `-R <owner>/<repo>` on every `gh` call.

```sh
overbridge gh issues <n> --repo <owner>/<repo> --json --fields number,kind,title,state,url,head,base
overbridge gh prs --repo <owner>/<repo> --search "<id>" --json --fields number,title,state,url,head,base
overbridge gh prs --repo <owner>/<repo> --head "<branch>" --json --fields number,title,state,url,head,base
```

These read through overbridge's shared cache in one GraphQL call and say how old each answer is; several numbers or
branches go in one command. Add `--fresh` when you are about to act on the answer.

- Exactly one open PR: take it.
- More than one: list them and ask which.
- None open: widen with `--state all`. A merged or closed match means its branch may be gone: say so
  and ask before going on.
- A fork PR lands on a local branch named `pr-<n>`: say so.

Show the title, branch and URL, and what you are about to do.

## 2. Claim and check out

Only through `overbridge`, never `git switch`, `git checkout <branch>` or `gh pr checkout`:

```sh
overbridge checkout <repo> '#<n>'      # or: overbridge checkout <repo> <branch>
overbridge status                      # confirm the claim and the head
```

If the claim is refused because another workspace holds the branch, look it up in `overbridge status --all`:

- Marked `iceboxed`: it has no Claude session to hand the PR to, so thaw it with this request, passing the PR
  URL from step 1 so its Claude needs to ask nothing:
  `overbridge thaw <workspace> --prompt "/pickup <pr-url> <anything else the user asked>"`.
  Its Claude reads its handoff, then picks the PR up. Tell the user which workspace took it and stop here.
  If `thaw` refuses, report why and stop.
- Marked `removing` (the refusal also says it is being removed): its claim goes once the removal ends. Run the same
  `overbridge checkout` again after a minute, up to three times, then report that it is still held and stop.
- Held by the watch (a `watch-<repo>-<n>` workspace, or one `overbridge watch ls` lists for this PR; `watch` has no
  tool yet, so run `overbridge watch ls` in Bash): the watch sends
  it a task when CI fails, a review bot comments or a conflict appears, and reopens its tab to do so, so a missing tab
  is not a dead end. Ask the user with `AskUserQuestion` whether to leave the PR to the watch, or to take it over:
  they open the workspace with `overbridge tab <workspace>` (or `W` on its `@prs` row to wake it now), or remove it
  with `overbridge rm <workspace>` so this checkout can run again. Do not try to wake or remove it yourself.
- Otherwise: stop and tell the user which workspace holds it.
A stacked PR pulls its whole stack. Say so, and treat the rest of this skill as running on the layer
you were asked for.

## 3. Match the remote

```sh
git fetch origin <branch>
git status -sb
git rev-list --left-right --count origin/<branch>...HEAD     # "<behind> <ahead>": which way local and remote differ
overbridge pr status --fresh    # when the branch has a PR: pushed, base.behind/conflicts, checks, threads, next
```

- Behind only: fast-forward with `git merge --ff-only origin/<branch>`.
- Ahead only: leave it. Those are unpushed commits. Tell the user.
- Both: the local branch has diverged. Show `git log --oneline origin/<branch>..HEAD` and ask whether to
  rebase onto the remote or reset. Never reset without asking.
- Dirty tree: stop and ask. Do not stash for the user.

## 4. Bring it up to date

Run `merge-main` (it rebases if the user wants linear history), or if the branch is a stack (then it
is `gh stack sync`). Skip it when `git log --oneline HEAD..origin/<default>` is empty.

## 5. Review feedback

Run `resolve-feedback` on the PR. It also confirms mergeability. If the PR has no review
comments it stops after a short note, which is fine.

## 6. CI

Anything pushed in steps 4 and 5 starts CI again: do not wait on it. If CI was already failing before your push, read the
checks once with `overbridge pr-checks <repo> --pr <n>` and fix what this branch caused, as `ship-pr`'s `ci.md` says. Then
stop once everything is pushed and say CI is left to the watch. Never report a build green you did not see green.
When `overbridge ship prepare` prints `"watch": false` (the watch is off, or does not cover this repo or this PR), nothing
follows CI for you: say so, and give the user the PR's checks link instead.

## 7. Report

When the PR turns out to be merged or closed and there is nothing to push, run `overbridge cleanup mark --reason "<PR state>, nothing to do"` first.

One short block: PR title and URL, branch, how it was brought up to date, what was done with feedback,
and the CI status. List anything that needs the user: a human thread to answer, an approval gate, a
failure that is not from this branch.
