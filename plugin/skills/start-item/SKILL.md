---
name: start-item
description: Start work on a work item (GitHub issue or Jira ticket). Reads the item, runs the scope check, claims a branch named for it in this workspace, then enters plan mode to design the change and waits for the user to approve the plan and its scope. When `loop-item` calls it, it writes the plan and carries on. Use when the user says "start 123", "pick up ENG-123", "work on issue 123", "begin this item", or passes an item id and wants to start.
requires: gh-stack
---

# Start an item

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

> Prerequisite: the `gh-stack` skill. Run `overbridge prereqs` first; if it fails, stop and tell the user to install it.

```
orient → read the item → scope-item → [scope gate] → claim branch → plan mode
```

Scope comes before the branch: if the item splits, the branch belongs to the first slice.

## Extensions

Extension files can add to this skill without changing it. At each step marked `ext: <phase>`, read it from the `overbridge skill begin` call in step 1 (it also checks prereqs and returns the workspace, claims and config). `ext.<phase>` in its JSON is that phase's text, left out when empty: follow it at the step as well as this skill. If `ok` is false, report `error` and stop; run `next` only to show the cause. Where
the two conflict, the extension wins. Its phases: `read-item`, `plan`.

## Arguments

An item id (`123`, `#123`, `ENG-123`). Ask for it if missing.

## 1. Orient

```sh
overbridge skill begin start-item --phase read-item,plan   # prereqs, workspace, claims, ext text, project-management.name; ok:false means stop and say why
overbridge config check            # the repo's overbridge.yml must validate
```

If the item belongs to a repo this workspace does not hold yet, `overbridge checkout <repo> <branch>`
adds it in step 4. If `project-management` is unset, stop: tell the user to add it to `overbridge.yml`.

## 2. Read the item

`ext: read-item`: use `ext.read-item` from `skill begin` if present (what to read and record about the item).

```sh
overbridge item brief <id>
```

One JSON document: title, body, the newest comments, lineage, the open PRs and branches naming the item, the
workspaces claiming it (`claimedBy`, `mine`) and its `proposedBranch`. A body past 4000 characters has
`bodyTruncated`; read the rest with `overbridge gh issues <id> --body`. If it prints `{"ok":false,...}`, run its `next` command
and go on from that step (a Jira item has no body or comments in it: use `jira issue view <id> --comments 20`).
Extract: the goal, the acceptance criteria by letter (`A`, `B`), linked or blocking items, and any
clarification in the comments. Unlettered criteria on an older item: letter them in order for the
plan, and offer to write the letters back with `overbridge item edit <id> --body-file -` (body on stdin, no shell quoting).

If `prs` holds an open PR that covers it, stop and offer `pickup` instead of starting again.

## 3. Scope gate (STOP on SPLIT or CLARIFY)

Run the `scope-item` skill on the id. `SPLIT` and `CLARIFY` are hard stops: surface them and wait.
On `SPLIT`, continue with the first slice's id only. Keep the verdict and its one-line reason for the plan.

## 4. Claim the branch, in a workspace of its own

Each item gets its own workspace, named for it (`ENG-123`, `gh-app-12`). Look at `overbridge status`:

- **This workspace is already on this item** (`mine` in the brief, or a claimed branch whose `overbridge item from-branch` is `<id>`; `null` means the branch names no item):
  `overbridge start` opened it for you. Go to step 5.
- **This workspace holds no claims** (a fresh `scratch` or by-hand workspace): claim in place.
- **Anything else** (a stack, an item that builds on this workspace's open PR, a `task/` branch with no PR, a claim for a different item): read `claim.md` (this skill's folder) and follow the case that matches.

Claiming in place:

```sh
overbridge checkout <repo> <proposedBranch from the brief>
```

`overbridge checkout` claims the branch for this workspace and refuses if another workspace holds it.
If it refuses, stop and tell the user which one does. Never use `git switch` or `git checkout`.

If the branch already exists with commits, say so and ask whether to continue on it.

## 5. Plan mode

Run `overbridge phase plan` so the sidebar shows the workspace as planning.

`ext: plan`: use `ext.plan` from `skill begin` if present (what the plan must cover).

Enter plan mode. The plan has these sections:

- **Scope**: the scope verdict and its reason, so approving the plan approves the scope.
- **Goal**: one sentence.
- **Acceptance criteria**: the lettered list, copied from the item.
- **Approach**: ordered steps, riskiest first. Name the files and modules touched.
- **Test approach**: for each criterion, the test that proves it and at what level (unit, integration,
  end to end), or why it is not worth a test. Use the repo's own commands from
  `overbridge config get commands.test` and `commands.typecheck` (unset means the repo has none), each run
  through `overbridge check <repo> -- <command>`.
- **Open questions**: anything you could not settle from the item.

Do not start implementing. The plan ends at the user's approval, which covers the plan and its scope.

**Called from `loop-item`:** skip plan mode. Write the same sections as a short text block, then return to the loop without waiting. A `SPLIT` or `CLARIFY` verdict still stops it.
