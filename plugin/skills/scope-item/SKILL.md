---
name: scope-item
description: 'Check a work item is one goal and say PROCEED, SPLIT or CLARIFY. Use for "scope this", "is this too big", or from loop-item.'
---

# Scope an item

Decide whether one branch and one PR can finish this item. Read-only: nothing is created, edited or transitioned.

## Extensions

At each step marked `ext: <phase>`, run `overbridge skill begin scope-item --phase verdict` once, before the first step (it also checks prereqs and returns the workspace, claims and config). `ext.<phase>` in its JSON is that phase's text, left out when empty: follow it at the step as well as this skill; the extension wins a conflict. If `ok` is false, report `error` and stop; run `next` only to show the cause.

## Arguments

An item id (`123`, `#123`, `ENG-123`). Ask for it if missing.

## Read the item

```sh
overbridge item brief <id>         # title, body, newest comments, lineage, PRs, claim, branch
```

Skip this when `loop-item` already ran it. A body past 4000 characters has `bodyTruncated`: read the rest with
`overbridge gh issues <id> --body`. A Jira item has no body or comments in the brief: use `jira issue view <id> --comments 20`.

Read linked or parent items too, when the body names them.

## Judge

Check each against the body and quote the line that decides it:

- **One goal.** Can the title be written without "and"? Two independent outcomes mean two items.
- **Checkable done.** Every acceptance criterion is something a test, a command or a look at the
  running app can confirm. "Improve", "clean up" and "make better" with no measure are not.
- **One reviewable PR.** Rough size: how many areas of the codebase change, and does anything need to
  land before the rest (a migration, an API, a rename)? Compare with `overbridge stack policy`: within `single-pr-lines` is one PR with commits; more layers than `max-depth` is a `SPLIT` into separate items.
- **No hidden decision.** A choice the item leaves open (which library, which behaviour) that the
  author, not you, must make.

## Verdict

`ext: verdict` (what to record with the verdict, such as an estimate).

Print exactly one of:

- `PROCEED`: one goal, checkable, reviewable as one PR. One line of why.
- `SPLIT`: list the slices, each with its own goal, its acceptance criteria and its order (what must
  land first). The first slice is the one to run now.
- `CLARIFY`: list the questions, each naming the line of the item that is unclear. Do not guess
  answers.

When `SPLIT` or a closed duplicate leaves nothing to run in this workspace (the slices are filed for other workspaces), run `overbridge cleanup mark --reason "split into <ids>" --items <ids>` after filing. A `CLARIFY` stays open: do not mark it.

With `closeFully.on` (`overbridge ship prepare` prints it), no PR may close only part of an item, so an item that would leave work over is a `SPLIT` now: the parent becomes the epic, each slice a child, and the parent closes only once its children do. Never `PROCEED` expecting to follow up later.

`SPLIT` and `CLARIFY` are stops: put them to the user and wait. Never carry on unsplit on their behalf.

To file the slices after the user agrees, one per slice:

```sh
overbridge item create --title "<slice title>" --body-file - --parent <id> <<'EOF'
<slice body with its acceptance criteria>
EOF
```

Add `--label` as the repo's convention asks. Write every body by the `writing` skill (`../writing/SKILL.md`).
