---
name: scope-item
description: 'Check a work item is one goal and say PROCEED, SPLIT or CLARIFY. Use for "scope this", "is this too big", or from loop-item.'
---

# Scope an item

Decide whether one branch and one PR can finish this item. Read-only: create, edit and transition nothing, except the estimate below.

## Extensions

Call `mcp__overbridge__skill_begin {"skill": "scope-item", "phase": "verdict"}` once, before the first step (it checks prereqs and returns the workspace, claims and config). At each step marked `ext: <phase>`, follow `ext.<phase>` from its JSON (left out when empty) as well as this skill; the extension wins a conflict. If `ok` is false, report `error` and stop; run `next` only to show the cause.

## Arguments

An item id (`123`, `#123`, `ENG-123`). Ask for it if missing.

## Read the item

```text
mcp__overbridge__item_brief {"id": "<id>"}  # title, body, newest comments, lineage, PRs, claim, branch
```

Skip this when `loop-item` already ran it. A body past 4000 characters has `bodyTruncated`: read the rest with
`overbridge gh issues <id> --body`. A Jira item has no body or comments in the brief: use `jira issue view <id> --comments 20`.

Read linked or parent items too, when the body names them.

## Judge

Check each against the body and quote the line that decides it:

- **One goal.** Can the title be written without "and"? Two independent outcomes mean two items.
- **Checkable done.** Every acceptance criterion is something a test, a command or a look at the
  running app can confirm. "Improve", "clean up" and "make better" with no measure are not.
- **One reviewable PR.** Rough size: how many areas of the codebase change? Does anything need to land before the rest (a migration, an API, a rename)? Compare with `mcp__overbridge__stack_policy`: within `single-pr-lines` is one PR with commits; more layers than `max-depth` is a `SPLIT` into separate items.
- **No hidden decision.** A choice the item leaves open (which library, which behaviour) that the
  author, not you, must make.

## Verdict

`ext: verdict` (what to record with the verdict, such as an estimate).

## Estimate

When `mcp__overbridge__config_get {"key": "project-management.sync.estimate-field"}` is set, estimate the item (story points 1, 2, 3, 5, 8 or 13, unless `ext: verdict` names another scale) and write it, after a `PROCEED` only:

```text
mcp__overbridge__item_edit {"id": "<id>", "estimate": "<points>"}
```

It writes only a blank field. On `"differs": true`, report the existing value beside yours and leave it.

## Print

Print exactly one of:

- `PROCEED`: one goal, checkable, reviewable as one PR. One line of why.
- `SPLIT`: list the slices, each with its own goal, its acceptance criteria and its order (what must
  land first). The first slice is the one to run now.
- `CLARIFY`: list the questions, each naming the line of the item that is unclear. Do not guess
  answers.

A `SPLIT` or a closed duplicate can leave nothing to run in this workspace (the slices are filed for other workspaces). Then, after filing, call `mcp__overbridge__cleanup_mark {"reason": "split into <ids>", "items": "<ids>"}`. A `CLARIFY` stays open: do not mark it.

With `closeFully.on` (`mcp__overbridge__ship_prepare` prints it), no PR may close only part of an item. So an item that would leave work over is a `SPLIT` now: the parent becomes the epic and each slice a child. The parent closes only once its children do, and may close automatically then: file every slice now, and make any acceptance criterion of the parent itself a child, not a box on the parent. Never `PROCEED` expecting to follow up later.

An item that is only blocked is not a question. When nothing can ship until another open item lands, say which, run `mcp__overbridge__wait {"workspace": "<this workspace>", "until": ["issue-merged:<owner>/<repo>#<n>"]}` and end the turn. A blocker that is not a GitHub issue waits on its open PR (`pr-merged:<owner>/<repo>#<n>`); with no PR, ask. An armada member blocked by another item of its armada runs `mcp__overbridge__armada_blocked {"on": "<item>", "why": "<why>"}` instead of `wait`. Do not ask whether to park or stop, do not start the blocker's workspace and do not mark this one for cleanup. Ask only when a part could ship now.

`SPLIT` and `CLARIFY` are stops: put them to the user and wait. Never carry on unsplit on their behalf.

To file the slices after the user agrees, one per slice:

```sh
overbridge item create --title "<slice title>" --body-file - --parent <id> <<'EOF'
<slice body with its acceptance criteria>
EOF
```

Then edit the parent (`overbridge item edit <id> --body-file -`) so no box is left unticked: `- [x] <criterion> (moved to #<n>)`. Add the `keep-open` label to a parent that must stay open with no open child, creating the label if the repo lacks it.

An `armada` field in the answer means the armada starts that slice: do not run or stack any such slice here, and tell the user the order they must land in.

Add `--label` as the repo's convention asks. Write every body by the `writing` skill (`../writing/SKILL.md`).
