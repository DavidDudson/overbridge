---
name: loop-item
description: Run a work item (GitHub issue or Jira ticket) end to end: start it, plan, implement, self-review, open the PR and get it to a green build, or hand it to overbridge's watch. Runs without stopping, except when the scope gate says the item is too big or unclear. Use when the user wants the whole lifecycle driven in one go ("loop 123", "run ENG-123 end to end", "take this issue through to a PR", "do the full process on this item").
requires: gh-stack
---

# Loop an item

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

> Prerequisite: the `gh-stack` skill. Run `overbridge prereqs` first; if it fails, stop and tell the user to install it.

```
start-item (incl. scope gate) → plan → implement → commit → self-review → ship-pr → green build (or the watch)
```

This skill chains other skills and does not redo their steps: invoke `start-item`
and `ship-pr` (and `mob-review` when the `overbridge-review` plugin is installed; `ship-pr` itself needs that plugin unless `review.ship-pr` is `false`).

## Arguments

An item id (`123`, `#123`, `ENG-123`). Ask for it if missing.

## 1. Start

Run `start-item` with the id, in loop mode: it orients, scope-checks, claims the branch and writes the
plan as text, without entering plan mode or waiting for approval. Its read of the item is one `overbridge item brief <id>` call: reuse that brief for the later steps instead of reading the item again.
The scope gate is the one stop in this loop: on `SPLIT` or `CLARIFY`, wait for the user. If the item
splits, this loop runs the first slice only. The rest are separate runs, stacked with `gh stack add` in this
same workspace: never a new workspace for a layer.

Workspace: stay in the one you are in when the work is related (the affinity table in the `workspace` skill's `items.md` (`../workspace/items.md` from this skill's folder)).
A `task/` claim with no PR re-binds to the item (`start-item` step 4); do not open a second workspace for it.

## 2. Plan (no stop)

Run `overbridge phase plan` (the sidebar's progress bar reads it until a PR exists).

The plan from step 1 is your own working order, not a gate. Go straight on to implementing. Keep it
for the PR body's summary, and for the check in step 3 that the work has not outgrown it.

## 3. Implement

Run `overbridge phase implement` (`overbridge phase implement --stack <n>/<m>` for layer n of an m-layer stack).

- Follow the plan's order, riskiest first.
- Write tests as the plan's test approach says. If that changes while you work, tell the user.
- Match the surrounding code and the repo's `CLAUDE.md`.
- Verify with the repo's own commands once the change for this push is done (not after each edit), cheap affected typecheck and lint first and the slow test run last, so a failure stops early:
  ```sh
  overbridge config get commands.test        # unset: the repo has none, say so
  overbridge config get commands.typecheck
  overbridge config get commands.lint
  overbridge config get commands.format
  ```
  Scope every run to what the branch changed: one file, one project, or the repo's affected-only mode (such as `nx affected -t <target> --base=origin/<base>` or `vitest run --changed origin/<base>`, where `<base>` is the PR's base: the stack base on a stacked layer, else the default branch; use the local branch name of the layer below when it is not on origin yet). CI runs the full suite, and `overbridge check` refuses an unscoped run: `nx run-many` with no `-p`, a `-p` list over the cap or a `*`/`tag:` pattern, `nx affected --all`, a `test`/`test:unit` target or vitest or jest run with no `--changed`, `--related` or spec file path, and `--skip-nx-cache`. When it refuses the repo's configured command, scope that command as the message says (add `--changed origin/<base>`, after `--` for a package script, or the changed spec paths) rather than working around the check.
  Run `test`, `typecheck` and `lint` through the check queue: `overbridge check <repo> -- <command>`. Run `format` through `overbridge shell <repo> -- <command>`.
  Exit 124 means a check hit the hard time limit: split it into smaller, tighter-scoped checks and run each, and report it only
  when one file or one project still hits the limit. Exit 137 means it stopped using CPU and 75 that it could not start in time:
  report it rather than retrying in a loop.
- If the work shows the plan was wrong, re-plan in place and carry on. Stop only when the item has
  outgrown its scope (it now touches work the scope check would have called a `SPLIT`): put that to the
  user and wait.

## 4. Commit, then self-review

When `review.ship-pr` is `false`, run `overbridge phase mob-review` before the panel run below.

Commit the change (Conventional Commits, `Refs <id>` in the body, no secrets) but do not push yet.
Review sees only committed work.

`ship-pr` runs `mob-review` on the branch before it pushes (its step 5, unless `review.ship-pr` is `false`), so
that is the self-review: do not run the panel here as well. When `review.ship-pr` is `false` and the `mob-review`
skill is available, run it here on the branch instead, against the default branch, or on a stacked layer against
the local branch of the layer below. Tell it not to push: `ship-pr` pushes after its own checks. It fixes the small clear-cut
findings on your own branch. Anything left at `change-requested` is a stop: fix it now, or accept it with a
stated reason, with the user. If `mob-review` is not installed, read your own diff once for correctness, tests
and leftovers before moving on.

## 5. Ship

Run `ship-pr`. It opens the PR without asking on a repo you own, and asks first on anyone else's. Put `Closes <id>` in the PR body when
this PR finishes the item, and `Refs <id>` when it does not. Run the humanizer pass over the PR body.

## 6. Green build

When `ship-pr` handed a single PR to overbridge's watch (its steps 10-11), skip this step: the turn ends with the PR open, and the
watch brings the workspace back when CI fails, a conflict appears or a review bot comments. Otherwise (a stack, a split, or a run the watch started) `ship-pr` step 10 does this; keep going until it ends. Wait only with `overbridge ci wait` (never `gh pr checks --watch`, which hangs on an approval gate, nor a `for`/`while`/`sleep` loop over `gh`). If the guard refuses `ci wait`, the watch has this PR: stop and leave CI to it. Where it ran, read every failure's log with `overbridge ci logs <repo> --pr <n>`, fix what this branch caused, push, and watch
again. Rerun a flaky job (a 5xx while downloading a tool in a setup step is one) at most twice. Stop
and report when a failure is not from this branch or the rerun budget is spent, naming each check
that is not green. Every push after this (a review fix, a merge of main) starts the watch again. Do
not loop on human review comments: that is `resolve-feedback`, run on its own when the reviews land.

## Report

A run that ends with no PR (a `SPLIT` whose slices were filed for other workspaces, an item that was already done or a duplicate, a block you cannot clear) ends with `overbridge cleanup mark --reason "<why>" [--items <filed ids>]` once nothing is uncommitted or unpushed, so the orchestrator can remove the workspace.

One line: item id, branch, PR URL, build status ("left to the watch" when step 6 was skipped), and what the review left for the user. When the loop
spun off follow-up items, name them and say where each should run, per the table in the `workspace` skill's `items.md` (`../workspace/items.md` from this skill's folder).

## Rules

- Never skip the scope gate. Apart from it, do not stop to ask: not for plan approval, for the PR, or for
  the build.
- Never push or open the PR before the self-review.
- Never switch branches with `git switch` or `git checkout`; use `overbridge checkout`.
- Write files and commands for the shell the user runs, and do not assume bash.
