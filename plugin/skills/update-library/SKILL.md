---
name: update-library
description: 'Upgrade a dependency to a target version under a tech-debt item, through to a PR. Use for "update X to vN", "bump Z". audit-vulns also runs it.'
requires: gh-stack
---

# Update library

> Prerequisite: the `gh-stack` skill. Call `mcp__overbridge__prereqs {}` first; if it fails, stop and tell the user to install it.

Upgrade one dependency, or a batch of them (see *Batch mode*), to a target version, as a tracked and shipped tech-debt change:

```
resolve versions → research changelog/breaking/deprecations → build template
  → loop-item --tech-debt (item body = template)
    → loop-item → implement upgrade + migrations → ship-pr (PR body = template)
```

`loop-item --tech-debt` files the item and runs it (scope gate, plan approval, implement, ship-pr). This skill does only the library-specific work: version research, the template, the code migration and the deprecation judgment call.

## Extensions

Extension files can add to this skill without changing it. Call `mcp__overbridge__skill_begin {"skill": "update-library", "phase": "create-item,prose"}` once, before the first step (it also checks prereqs and returns the workspace, claims and config). At each step marked `ext: <phase>`, follow `ext.<phase>` from its JSON (left out when empty) as well as this skill. If `ok` is false, report `error` and stop; run `next` only to show the cause. Where
the two conflict, the extension wins. Its phases: `create-item`, `prose`.

## Guard

```sh
echo $OVERBRIDGE_NAME
```
```text
mcp__overbridge__config_check {}
```

Empty `OVERBRIDGE_NAME` → stop: run this from a Claude session inside an overbridge workspace. A failing `config check` → stop and say what is wrong.

## Arguments

Free text naming the library and, ideally, the target version. Examples: `update vue-router to 4.5`, `bump axios to latest`, `upgrade pydantic`.

If the library is missing, ask which one. If the target version is missing, default to **latest stable** and state that you did.

Two optional forms:

- **Several libraries** (`bump axios to 1.20.0, undici@6 to 6.28.0, dompurify to latest`): batch mode, below.
- **An existing item id** (`123`, `#123`, `ENG-123`), as `audit-vulns` passes for items it filed up front:
  1. Read the libraries and versions from the item body.
  2. Run Phases 1 to 3 to fill in whatever the body left out.
  3. Update the item body with the result (`overbridge item edit <id> --body-file -`).
  4. In Phase 4, invoke `loop-item` on that id instead of `loop-item --tech-debt`. Never file a second item for the same work.

## Find the ecosystem

Read `ecosystem.md` (this skill's folder) before Phase 1. It names the manager's commands (latest-version query, dedupe, refresh) and how to run the repo's checks and installs.

## Batch mode: several libraries, one item, one PR

Read `batch.md` when the arguments name several libraries or `audit-vulns` passes a batch item.

## Phase 1: Resolve from/to versions

- **From**: the version currently installed. Read it from the manifest **and** confirm the resolved version in the lockfile: a manifest range is not the installed version. Read both from the default branch, not the workspace's current branch (an earlier item's branch may already have bumped it). Run `git fetch origin`, then `git show origin/<default>:<path>/<manifest>`, and the same for the lockfile. Claim nothing here; Phase 4's `loop-item --tech-debt` does.
- **To**: the user's target, or latest stable (the latest-version query in `ecosystem.md`; `npm view <lib> versions --json` for the full list).
- If the from→to range crosses multiple majors, cover every major in between in the changelog and breaking-change work, not just the endpoints.

State both versions explicitly before continuing.

## Phases 2 and 3: Research, then build the template

Read `research.md` (beside this file) and follow it: Phase 2 (changelog, breaking changes, deprecations, links) and Phase 3 (the item and PR body from `TEMPLATE.md`). Run it every time, including for an existing item id.

## Phase 4: File the item and start the lifecycle

`ext: create-item`: use `ext.create-item` from `skill begin` if present (how to file the item).

Given an existing item id: update its body with the filled template, then invoke **`loop-item`** with that id and skip the rest of this phase.

Otherwise invoke **`loop-item --tech-debt`** with the filled template as the problem description and item body. It files the item under the repo's tech-debt container (`project-management.tech-debt`), then runs it. The template is already the full body: pass it as the item description instead of the usual minimal problem plus acceptance criteria. Tell it to skip its step 1a investigation.

`loop-item` stops for the user to approve its plan (plan mode; with `loop.approve: auto` it writes the plan and carries on). Put the migration plan (Phase 5) in it. Its other stop is the scope gate (`SPLIT` or `CLARIFY`).

Stay in this workspace for related work (the affinity table in the `workspace` skill's `items.md` (`../workspace/items.md` from this skill's folder)). An upgrade that must land on top of another open upgrade is a layer (a bump that needs the previous major first). Use `gh stack add` here, never a new workspace. Independent upgrades each get their own item and workspace.

## Phase 5: Implement (bump, migrate, judge deprecations)

During the implement phase:

1. **Bump the version** in every manifest that declares it. Respect the repo's single-version policy if it has one (a syncpack or `cargo deny` config, a shared version catalogue). Install with the repo's install command. If the registry is unreachable (timeout, `ERR_SOCKET_TIMEOUT`, `FetchError`), stop and ask the user to restore access (VPN, proxy, credentials). Don't retry.
2. **Tidy the dependency tree** (every run, single or batch). Do this after the install and before verifying, so the PR leaves lockfile and policy exceptions tidier:
   - **Dedupe.** Run the manager's dedupe from `ecosystem.md` (re-read it now if it is out of context) and commit the lockfile change in this PR. A bump can strand an older copy of a shared transitive. Dedupe can move a direct dependency when a range already admits a newer version. If it does, name it in the PR's Dependencies block and cover it in step 5.
   - **Stale exceptions.** If the repo keeps policy exceptions, drop each that is no longer needed. Examples are pnpm's `trustPolicyExclude` and `minimumReleaseAgeExclude`, npm `overrides`, yarn `resolutions`, cargo-deny skips and audit ignore lists. Delete one, re-run the check that justified it, and leave it deleted only if the check stays clean. For trust exceptions, run `pnpm dedupe --check`, since a frozen install never re-resolves and never shows the error. For the rest, run the audit or resolver. An exception pinned to a version released more than three days ago is a candidate for removal under a release-age policy.

   Removing an exception only tightens policy, so it needs no approval. Adding one still does (see `audit-vulns`). List each removed entry in the PR's Dependencies block.
3. **Carry out every breaking-change migration that affects us** (mandatory). This is the minimum shippable change: after it, the project builds, typechecks and tests pass on the new version.
4. **Deprecations are a judgment call (optional):** when Phase 2 found any, read `deprecations.md` (this skill's folder). Apply small ones now, defer large ones to follow-up items, and say why in the template.
5. Verify with the **smallest** scope that proves it: the repo's `commands.typecheck`, then `commands.test` on the touched files or project only, or the repo's affected-only mode. CI runs the full suite.

The mandatory breaking-change code always ships, plus any small deprecations you judged safe. Large deprecations become follow-up items: filed ones go in the PR, unfiled recommendations stay in chat.

## Phase 6: PR

`ship-pr` (via the lifecycle) opens the PR. When `approvals.comments` is `true` it first runs `propose-changes` in comments mode (its step 4a). So the migration's diff stays comment-free for the panel, and the user approves any comment worth keeping in the propose review. Put the filled library-update template (heading demoted to `###`) in a collapsed **Dependencies** block of the PR description, in place of generic per-dependency detail. Carry the Migration plan's mandatory migrations into the visible summary bullets, and filed deferred deprecations into a **Deprecations** line linking each item. Drop unfiled ones from the PR copy of the template, along with any other unfinished work it lists.

The item body stays the full library-update template.

## Report

One-line summary: library (or, for a batch, each library), from→to, the item as a link, the PR as a link and build status. Add a count of deprecations applied vs deferred (with links to the follow-up items).

## Rules

- Delegate the lifecycle to `loop-item` (`--tech-debt`) / `ship-pr`. Never reimplement item creation, branching or PR logic.
- Always resolve the real installed version, never the manifest range.
- **Publish the verdict, not the route to it.** Each row states what changed and what it means for this repo. If a later phase overturns a verdict, rewrite the row instead of narrating the correction. Write no "I first read this as types-only and was wrong" and no "turned out to be".
- **Keep it short.** A reviewer needs the breaking-change table, the callsites and what shipped. No "worth flagging", no commentary on what your local checks caught or missed, no changelog dump of unrelated minor-release features. If a fact would not change what a reviewer does, cut it.
- **Approvals.** From `mcp__overbridge__ship_prepare`'s `approvals`, or the workspace `CLAUDE.md`'s "Approvals" section. In the migration and in any fix:
    - While `approvals.comments` is `true`, add no comments or commented-out code. The one exception is a TODO that carries a ticket id: `TODO(1234)`, or the tracker key, as in `TODO(ENG-123)`.
    - If a kind of docs change (`approvals.agent-files`, `readmes`, `docs`) is `true`, leave it to `propose-changes`. Leave existing comments alone unless the code they describe is deleted.
- Always include blog-announcement and migration-guide links when they exist.
- Deprecation migrations are optional and decided per cluster: apply small ones, defer large ones so they don't bloat the upgrade PR.
- Every run ends with a dedupe and drops stale policy exceptions (Phase 5, step 2), so the tree never needs its own dedupe item.
- Respect `loop-item`'s two stops, the scope gate and plan approval (the latter skipped under `loop.approve: auto`), and the registry-access rule for installs.

## Published text

`ext: prose`: use `ext.prose` from `skill begin` if present (rules for the text you publish).

Write the item body and the PR description by the `writing` skill (`../writing/SKILL.md`), edits included. After the write, read the text back (`overbridge gh issues <id> --body`, `jira issue view`, `overbridge gh issues <pr> --body`) and confirm what landed matches what you sent. A write can silently drop a section.
