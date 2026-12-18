---
name: loop-item
description: Run a work item (GitHub issue or Jira ticket) end to end: read it, run the scope check, claim the branch, plan and stop for approval (unless `loop.approve: auto`), implement, self-review, then open the PR for overbridge's watch (unless `--no-pr`). With `--tech-debt "<problem>"` it first investigates the problem and files it as a tech-debt item (the old loop-tech-debt skill), then runs it. Use for "start 123", "work on ENG-123", "loop 123", an item id the user wants to begin, or "loop tech debt", "there's tech debt in X, fix it and track it", "file a tech-debt item for this and do it", "clean this up under an item".
requires: gh-stack
---

# Loop an item

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

> Prerequisite: the `gh-stack` skill. Run `overbridge prereqs` first; if it fails, stop and tell the user to install it.

```
orient → read the item → scope gate → claim branch → PLAN MODE (approval) → implement → commit → self-review → ship-pr → the watch
```

Two modes, set per run:

| mode | after self-review |
| --- | --- |
| **full** (default) | `ship-pr`: open the PR, then leave it to the watch |
| **stop before PR** (`--no-pr`, or `loop.pr: false` in `overbridge.yml` / the root `config.yml`) | stop with the reviewed work committed on the claimed branch; push nothing and open no PR |

Both modes stop for the user at the scope gate (`SPLIT`/`CLARIFY`) and at plan approval, and again only if the work outgrows its scope (step 6) or a review finding cannot be fixed (step 7). Approving the
plan is the point of starting an item, so it is never skipped, and approving it continues straight into the work. The one exception is `loop.approve: auto` (default `ask`), for runs nobody watches: the loop then treats its own plan and scope as approved and carries on; the scope gate still stops it.

This skill is the only item entry point and chains other skills without redoing their steps: `scope-item`,
`ship-pr` (and `mob-review` when the `overbridge-review` plugin is installed; `ship-pr` itself needs that plugin unless `review.ship-pr` is `false`).

## Extensions

Extension files can add to this skill without changing it. At each step marked `ext: <phase>`, read it from the `overbridge skill begin` call in step 1 (it also checks prereqs and returns the workspace, claims and config). `ext.<phase>` in its JSON is that phase's text, left out when empty: follow it at the step as well as this skill. If `ok` is false, report `error` and stop; run `next` only to show the cause. Where the two conflict, the extension wins. Its phases: `read-item`, `plan`, `create-item` (`--tech-debt` only; extension files kept for the retired loop-tech-debt skill must move to `ext/loop-item/create-item.md`).

## Arguments

An item id (`123`, `#123`, `ENG-123`), then optional flags. Ask for the id if missing. With `--tech-debt` the argument is instead a **problem description** in free text (ask what the tech-debt problem is if none is given), and step 1a files the item and supplies the id.

- `--tech-debt`: the argument is a described problem, not an id. Investigate it, file it as a tech-debt item (step 1a), then run the item as below.
- `--no-pr`: stop before the PR (mode 2).
- `--pr`: open the PR, overriding `loop.pr: false`.

Anything else after the id is the user's extra instruction: follow it as well as this skill. Resolve the mode in step 1.

## 1. Orient

```sh
overbridge skill begin loop-item --phase read-item,plan,create-item --config loop.pr,loop.approve   # prereqs, workspace, claims, ext text, loop.pr, loop.approve; ok:false means stop and say why
overbridge config check            # the repo's overbridge.yml must validate
```

Mode: `--no-pr` means stop before the PR, `--pr` means full; with neither, `config.loop.pr` from the call above decides (`false` = stop before the PR, unset or `true` = full). Say which mode you are in when you present the plan. `config.loop.approve` (`ask` when unset) decides step 5.

If the item belongs to a repo this workspace does not hold yet, `overbridge checkout <repo> <branch>`
adds it in step 4. If `project-management` is unset, stop: tell the user to add it to `overbridge.yml`.

## 1a. File the item (`--tech-debt` only)

Skip this step unless `--tech-debt` was given. It frames and files the item; start, plan and PR logic stay in the steps below.

If `OVERBRIDGE_NAME` is empty, **stop**: this must run from a Claude session inside an overbridge workspace. Do not file an item or `cd` anywhere; name the current directory and say so. `overbridge config get project-management.name` must be set (step 1), since `overbridge item create` needs a provider.

**Investigate briefly** (skip this when the caller already hands you the full item body, as `update-library` does) so the item is concrete and the fix well framed:

- Locate the affected code. Use the Explore agent with `model: "sonnet"` for broad searches. No branch is claimed yet, so read the default branch rather than whatever the workspace has checked out: `git fetch origin`, then `git grep <pattern> origin/<default>` and `git show origin/<default>:<path>`. Hand those commands to the Explore agent too.
- Summarise **what** the debt is, **why** it is a problem, and a rough **fix approach**.
- Draft the item body with lettered acceptance criteria (`**A.**`, `**B.**`) and numbered sub-criteria where one criterion has several rules. Every criterion must be something a test, a command or a look at the running app can confirm.
- Size it from what you found. If the investigation could not bound the work, run `scope-item` before filing, and on `SPLIT` or `CLARIFY` stop and wait.

Keep it tight: this is framing, not the implementation. The detailed plan happens in step 5. File without asking.

**Where it runs.** Check what this workspace holds first (`overbridge status`), per the `workspace` skill's affinity table (`../workspace/items.md` from this skill's folder):

- A `task/` claim with no PR, or no claim: file the item and run it here. Step 4 re-binds a `task/` workspace to the item, so nothing is left filed with nowhere to work.
- A claim with an open PR, or local work: the item runs in its own workspace. File it, then give `overbridge start <repo> <id>` instead of continuing here. If the item stacks on this PR (it builds on it), run it here as a new layer with `gh stack add` instead (step 4). Ask once only when it could go either way.

**File it.** `ext: create-item`: use `ext.create-item` from `skill begin` if present (how to file the item). Run the humanizer pass over the body first, if the `humanizer` skill is installed.

```sh
overbridge item create --tech-debt --title "<title>" --body-file - <<'EOF'
<the filled body>
EOF
```

`--tech-debt` files it under the container named by `project-management.tech-debt` in `overbridge.yml`: a parent item id, or `label:<name>` to tag it instead. With that key unset the item is filed with no parent: tell the user, and offer to set the key. Never file a stray tech-debt item by hand with `gh issue create`. Add `--label` only where the repo's convention asks for it.

The command prints `{id,title,url}`. Report the id, title and URL as a link. Read the item back (`gh issue view <id>` or `jira issue view <id>`, per `project-management.name`) and confirm the body landed as sent: a write can silently drop a section. Then carry on with step 2 using the new id.

## 2. Read the item

`ext: read-item`: use `ext.read-item` from `skill begin` if present (what to read and record about the item).

```sh
overbridge item brief <id>
```

One JSON document: title, body, the newest comments, lineage, the open PRs and branches naming the item, the
workspaces claiming it (`claimedBy`, `mine`) and its `proposedBranch`. Reuse this brief for the later steps instead of reading the item again. A body past 4000 characters has
`bodyTruncated`; read the rest with `overbridge gh issues <id> --body`. If it prints `{"ok":false,...}`, run its `next` command
and go on from that step (a Jira item has no body or comments in it: use `jira issue view <id> --comments 20`).
Extract: the goal, the acceptance criteria by letter (`A`, `B`), linked or blocking items, and any
clarification in the comments. Unlettered criteria on an older item: letter them in order for the
plan, and offer to write the letters back with `overbridge item edit <id> --body-file -` (body on stdin, no shell quoting).

If `prs` holds an open PR that covers it, stop and offer `resolve-feedback` (it picks the PR up) instead of starting again.

## 3. Scope gate (STOP on SPLIT or CLARIFY)

Run the `scope-item` skill on the id. `SPLIT` and `CLARIFY` are hard stops: surface them and wait.
If the item splits, this loop runs the first slice only (continue with its id). The rest are separate runs, stacked with `gh stack add` in this
same workspace: never a new workspace for a layer. Keep the verdict and its one-line reason for the plan.

## 4. Claim the branch

Each item gets its own workspace, named for it (`ENG-123`, `gh-app-12`). Stay in the one you are in when the work is
related (the affinity table in the `workspace` skill's `items.md`, `../workspace/items.md` from this skill's folder). Look at `overbridge status`:

- **This workspace is already on this item** (`mine` in the brief, or a claimed branch whose `overbridge item from-branch` is `<id>`; `null` means the branch names no item):
  `overbridge start` opened it for you. Go to step 5.
- **This workspace holds no claims** (a fresh `scratch` or by-hand workspace): claim in place.
- **Anything else** (a stack, an item that builds on this workspace's open PR, a `task/` branch with no PR, a claim for a different item): the cases are below.

Claiming in place:

```sh
overbridge checkout <repo> <proposedBranch from the brief>
```

`overbridge checkout` claims the branch for this workspace and refuses if another workspace holds it.
If it refuses, stop and tell the user which one does. Never use `git switch` or `git checkout`.

If the branch already exists with commits, say so and ask whether to continue on it.

### Other cases

- **This workspace holds a stack** (`overbridge start <repo> --stack <id>...` built it; `overbridge status` shows a `stack`
  column and the prompt lists the layers): the item's branch is a layer already. If it is layer 1, go to step 5. For a
  later layer, run `gh stack up` until HEAD is on its branch, then `overbridge pr <repo>` to move the claim, and go to step 5.
  Never `overbridge checkout` or `gh stack init/add` a layer that exists.
- **The item builds on this workspace's open PR** (the user says "on top of this", or the item depends on the current branch): it is the next layer of a stack here. Run `gh stack add <branch>` (the item's branch, `overbridge item branch <id>`) after `gh stack init` on the current branch if it is not in a stack yet, then `overbridge pr <repo>` and go to step 5. Never a new workspace for a layer.
- **Its claim is a `task/` branch with no PR** (it filed this ticket, or spiked it): the work continues here. Run

  ```sh
  overbridge start <repo> <id>
  ```

  Inside a `task/` workspace it re-binds this workspace to the item: the item's branch is claimed in place
  from the task branch's HEAD, so its commits and uncommitted changes carry over, and the task branch is
  deleted (kept, with a log line, if the item branch already existed without its commits). No new workspace
  or tab. Go to step 5 here. If it refuses (the item is claimed elsewhere), stop and say which workspace holds it.
- **It holds a claim for a different item**: hand off. Run

  ```sh
  overbridge start <repo> <id>
  ```

  It creates the item's workspace, claims the item's branch there and opens a new tab in the background
  whose Claude runs `/loop-item <id>`. If the item already has a workspace it focuses that tab instead. Tell the
  user which workspace and tab it opened, then **stop**: the plan and the work happen in the new tab, not here.
  If `overbridge start` refuses (the branch or issue is claimed elsewhere), stop and say which workspace holds it.

## 5. Plan mode (STOP: the user approves)

Run `overbridge phase plan` so the sidebar shows the workspace as planning.

`ext: plan`: use `ext.plan` from `skill begin` if present (what the plan must cover).

Enter plan mode, in every mode and however the run started (typed, `overbridge start`, the orchestrator). The plan has these sections:

- **Scope**: the scope verdict and its reason, so approving the plan approves the scope.
- **Mode**: full, or stop before the PR.
- **Goal**: one sentence.
- **Acceptance criteria**: the lettered list, copied from the item.
- **Assumptions**: every guess the plan rests on, one line each, tagged `verified` (name the file or command), `asked` (the user's answer) or `assumed` (say what breaks if it is wrong). An `assumed` line a cheap look-up could settle is a defect: look it up. Move any `assumed` line that changes behaviour or scope to **Open questions**.
- **Design**: the data shape and the one owner of each piece of state. When the change crosses a module or crate boundary, give two shapes and say why this one.
- **Extension points**: what will vary next (languages, tools, keys, platforms), where a new case is added, and whether that is a data entry or a code edit. Prefer the data entry. `none: <reason>` is valid. Never add a table for a single case.
- **Approach**: ordered steps, riskiest first. Name the files and modules touched.
- **Not doing**: nearby work left alone on purpose.
- **Test approach**: for each criterion, the seam it is tested at, the test that proves it and at what level (unit, integration,
  end to end), or why it is not worth a test. Name the tests you expect to keep: a repro that proves the change once is deleted, not committed. Use the repo's own commands from
  `overbridge config get commands.test` and `commands.typecheck` (unset means the repo has none), each run
  through `overbridge check <repo> -- <command>`.
- **Open questions**: anything you could not settle from the item.

With `config.loop.approve` = `auto`: skip the stop. Write the same sections as a text block headed "plan and scope self-approved (loop.approve: auto)", keep it for the PR body, and carry straight on to step 6 in the same turn. A `SPLIT` or `CLARIFY` from step 3 has already stopped the run, so nothing here overrides the scope gate.

Otherwise do not implement before approval. When the user approves (the plan and its scope), carry straight on to step 6 in the same turn: approval is not the end of the run. If they change the plan or reject it, revise and ask again.
Keep the approved plan for the PR body's summary, and for the check in step 6 that the work has not outgrown it.

## 6. Implement

Run `overbridge phase implement` (`overbridge phase implement --stack <n>/<m>` for layer n of an m-layer stack).

- Follow the plan's order, riskiest first.
- Surgical diff: every changed line traces to an acceptance criterion or the plan. Do not tidy neighbouring code; mention unrelated problems in the report instead. Remove only what your change orphaned.
- When the diff grows past the plan's files or approach, stop and say so before going on.
- Write only the tests the plan says you will keep. If that changes while you work, tell the user.
- Match the surrounding code and the repo's `CLAUDE.md`.
- **Zero-comments mode.** When the workspace's `CLAUDE.md` has a "Zero-comments mode" section, or `overbridge ship prepare` prints `"zeroComments": true`, add no comments, no commented-out code and no README or docs edits; leave existing comments alone unless the code they describe is deleted. Do not add them to satisfy a reviewer either.
- Verify with the repo's own commands once the change for this push is done (not after each edit), cheap affected typecheck and lint first and the slow test run last, so a failure stops early:
  ```sh
  overbridge config get commands.test        # unset: the repo has none, say so
  overbridge config get commands.typecheck
  overbridge config get commands.lint
  overbridge config get commands.format
  ```
  Scope every run to what the branch changed: one file, one project, or the repo's affected-only mode (such as `nx affected -t <target> --base=origin/<base>` or `vitest run --changed origin/<base>`, where `<base>` is the PR's base: the stack base on a stacked layer, else the default branch; use the local branch name of the layer below when it is not on origin yet). CI runs the full suite, and `overbridge check` refuses an unscoped run: `nx run-many` with no `-p`, a `-p` list over the cap or a `*`/`tag:` pattern, `nx affected --all`, a `test`/`test:unit` target or vitest or jest run with no `--changed`, `--related` or spec file path, and `--skip-nx-cache`. When it refuses the repo's configured command, scope that command as the message says (add `--changed origin/<base>`, after `--` for a package script, or the changed spec paths) rather than working around the check.
  Run `test`, `typecheck` and `lint` through the check queue: `overbridge check <repo> -- <command>`. Run `format` through `overbridge shell <repo> -- <command>`.
  When the change touches tests, run `overbridge check <repo> --assertions` too: it fails a test with no assertion or a lowered coverage threshold, and warns on skipped or weakened tests. Fix the finding; never lower a threshold to pass.
  Exit 124 means a check hit the hard time limit: split it into smaller, tighter-scoped checks and run each, and report it only
  when one file or one project still hits the limit. Exit 137 means it stopped using CPU and 75 that it could not start in time:
  report it rather than retrying in a loop.
- If the work shows the plan was wrong, re-plan in place and carry on. Stop only when the item has
  outgrown its scope (it now touches work the scope check would have called a `SPLIT`): put that to the
  user and wait.

## 7. Commit, then self-review

When `review.ship-pr` is `false`, run `overbridge phase mob-review` before the panel run below.

Commit the change (Conventional Commits, `Refs <id>` in the body, no secrets) but do not push yet.
Review sees only committed work.

In zero-comments mode (`overbridge ship prepare` prints `"zeroComments": true`), `ship-pr` also runs `propose-changes` in comments mode before the panel (its step 4a). In stop-before-PR mode run `propose-changes` in comments mode yourself here, after the commit and before the panel below, and commit the files `propose_review` listed in `commit` as their own commit once the panel is done, then `propose_clear`.

In full mode, `ship-pr` runs `mob-review` on the branch before it pushes (its step 5, unless `review.ship-pr` is `false`), so
that is the self-review: do not run the panel here as well. In stop-before-PR mode, or when `review.ship-pr` is `false`, and the `mob-review`
skill is available, run it here on the branch instead, against the default branch, or on a stacked layer against
the local branch of the layer below. Tell it not to push: `ship-pr` pushes after its own checks. It fixes the small clear-cut
findings on your own branch. Anything left at `change-requested` is a stop: fix it now, or accept it with a
stated reason, with the user. If `mob-review` is not installed, read your own diff once for correctness, tests
and leftovers before moving on.

## 8. Ship (full mode only)

In stop-before-PR mode, skip steps 8 and 9: the work stays committed on the claimed branch, unpushed, with no PR.
Set no further phase, and go to the report. End the turn there: the branch is committed and reviewed, so say so and name `ship-pr` as the next step. Opening the PR later is `ship-pr`, run by the user or by a later `/loop-item <id> --pr`.

Run `ship-pr`. It opens the PR without asking on a repo you own, and asks first on anyone else's. Put `Closes <id>` in the PR body when
this PR finishes the item, and `Refs <id>` when it does not. Run the humanizer pass over the PR body.

## 9. Leave CI to the watch

`ship-pr` hands every PR to overbridge's watch (its steps 10-11), a stack's layers and a split's PRs included, so the turn ends
with the PRs open and everything pushed. Do not wait on CI: the watch brings the workspace back when CI fails, a conflict appears
or a review bot comments, and `ship-pr`'s `ci.md` says how to fix a failed build then. Do not loop on human review comments: that
is `resolve-feedback`, run on its own when the reviews land.

## Report

A run that ends with no PR (a `SPLIT` whose slices were filed for other workspaces, an item that was already done or a duplicate, a block you cannot clear) ends with `overbridge cleanup mark --reason "<why>" [--items <filed ids>]` once nothing is uncommitted or unpushed, so the orchestrator can remove the workspace.

Stop-before-PR mode: item id, branch, the commits left on it, and what the review left for the user; say that no PR was opened.
Full mode, one line: item id, branch, PR URL, build status ("left to the watch"), and what the review left for the user. When the loop
spun off follow-up items, name them and say where each should run, per the table in the `workspace` skill's `items.md` (`../workspace/items.md` from this skill's folder).

## Rules

- With `--tech-debt`, always file through `overbridge item create --tech-debt`, never a stray item; the step 1a investigation is a measurement, not a guess; do not ask before filing or before coding (the only stops are the scope gate and plan approval); commit messages and code comments are exempt from the humanizer pass.
- Never skip the scope gate, in any mode and however the run started. Never skip plan approval either, unless `loop.approve` is `auto`. Apart from those, do not stop to ask: not for the PR, or for
  the build.
- Never implement before the plan is approved (or self-approved under `loop.approve: auto`), and never end the turn once it is: approval continues into step 6.
- Never push or open the PR before the self-review, and never in stop-before-PR mode.
- Never switch branches with `git switch` or `git checkout`; use `overbridge checkout`.
- Write files and commands for the shell the user runs, and do not assume bash.
