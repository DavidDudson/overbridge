---
name: audit-vulns
description: 'Plan fixes for open Dependabot alerts, then drive each through update-library. Use for "audit vulns", "dependabot quick wins".'
disable-model-invocation: true
---

# Audit vulns

Turn the open advisories into a short, ordered set of upgrade items:

```
collect alerts → group by package → resolve fix route per package → classify (batch / own item / no fix)
  → report + proposed items  [STOP: user approves]
    → file items → update-library <id> (first one here, the rest in other workspaces)
```

This skill decides **what** to upgrade and **how to split it**. Don't reimplement the upgrade, the item body or the PR: they belong to `update-library` (which runs `loop-item --tech-debt` / `loop-item`).

## Extensions

Extension files can add to this skill without changing it. Call `mcp__overbridge__skill_begin {"skill": "audit-vulns", "phase": "create-item,prose"}` once, before the first step (it also checks prereqs and returns the workspace, claims and config). At each step marked `ext: <phase>`, follow `ext.<phase>` from its JSON (left out when empty) as well as this skill. If `ok` is false, report `error` and stop; run `next` only to show the cause. Where
the two conflict, the extension wins. Its phases: `create-item`, `prose`.

## Guard: only inside a workspace

```sh
echo $OVERBRIDGE_NAME
```
```text
mcp__overbridge__config_check {}
mcp__overbridge__config_get {"key": "project-management.name"}
```
```sh
gh repo view --json nameWithOwner -q .nameWithOwner
```

Empty `OVERBRIDGE_NAME` → stop and say `audit-vulns` must run from a session inside an overbridge workspace. The audit only reads, but its items need a workspace.

No `project-management` in `overbridge.yml` → the audit can run, but nothing can be filed. Say so up front.

`gh repo view` fails (not a GitHub repo, no auth) → Dependabot alerts are unavailable. Fall back to the ecosystem audit alone (Phase 1, step 2) and say the plan is less complete.

Below, `<owner>/<repo>` is the `nameWithOwner` that command printed, and `<default>` is the repo's default branch.

## Arguments

Optional filters, free text: a minimum severity (`high+`), a scope (`runtime only`, `dev only`), or packages to include or skip. Default: every open alert, all severities, both scopes.

## Phase 1: Collect

Read everything from `origin/<default>`, never from the workspace's current branch. Run `git fetch origin`, then `git show origin/<default>:<path>`; don't touch the working tree.

1. **Dependabot alerts** (the source of truth):

   ```sh
   overbridge gh api --paginate 'repos/<owner>/<repo>/dependabot/alerts?state=open&per_page=100' \
     --jq '.[] | {n: .number, url: .html_url, pkg: .dependency.package.name,
                  scope: .dependency.scope, rel: .dependency.relationship,
                  manifest: .dependency.manifest_path,
                  sev: .security_advisory.severity, ghsa: .security_advisory.ghsa_id,
                  summary: .security_advisory.summary,
                  range: .security_vulnerability.vulnerable_version_range,
                  fixed: .security_vulnerability.first_patched_version.identifier}'
   ```

   Save the output to the scratchpad; every later phase reads it. A 403 or 404 usually means Dependabot alerts are off for the repo or the token lacks access: say so, don't guess.
2. **The ecosystem's audit command** as a cross-check, when dependencies are installed. Run it through `overbridge shell <repo> -- <cmd>` (the repo's dev shell): `pnpm audit` / `npm audit` / `yarn npm audit`, `cargo audit`, `pip-audit`, `osv-scanner`. Report what it finds that Dependabot doesn't; don't block on it.
3. **Open Dependabot PRs**: `overbridge gh search 'author:app/dependabot is:open' --type prs --repo <owner>/<repo>`. When a package already has one that is green and covers every manifest, merge it as is. Otherwise, fold it into an item here and close the Dependabot PR with a link to ours. Say which.

## Phase 2: Group and resolve the fix route

Group alerts by **package + major line** (`axios@1`, `brace-expansion@2`), one row per group. For each:

- **Installed version(s)**: from the lockfile on `origin/<default>`, not the manifest range.
- **Target**: the lowest version that clears **every** open alert in the group (the max of their `fixed` values). Then take the latest patch on that line if it is older than the repo's release-age policy requires. Check the repo's config for the policy: pnpm `minimumReleaseAge`, a Renovate `minimumReleaseAge`. `npm view <pkg> time --json` shows publish dates. Never add a release-age exclusion to get round the policy without asking.
- **Fix route**, first match wins:

| Situation | Route | Breaking? |
| --- | --- | --- |
| Direct dep, target inside the declared major | bump in every manifest that declares it (respecting any single-version policy) | no |
| Transitive, parent's range already admits the target | lockfile refresh, then confirm the lockfile resolves the target (`pnpm up -r --depth Infinity <pkg>`, `npm update <pkg>`, `cargo update -p <crate>`, `uv lock --upgrade-package <pkg>`) | no |
| Transitive, a parent exact-pins it, target inside the same major | override scoped to the major (`<pkg>@<major>: <target>` in pnpm `overrides`, yarn `resolutions`, npm `overrides`) | no |
| Transitive, a newer **parent** release drops the vulnerable range | bump the parent (`pnpm why -r <pkg>`, `npm explain <pkg>`, `cargo tree -i <crate>` names it); classify the parent's own from→to | depends on parent |
| Target is a new major (direct, or parent must cross a major) | upgrade across the major | yes |
| `fixed` is empty, or the only fixed line is out of reach | no fix available | n/a |

  Check the existing overrides block first: a pin there may be what holds the package on the vulnerable version.
- **Breaking?** A "no" row is a claim that needs evidence before it goes in the batch. Skim the releases between installed and target (`gh release list` / changelog) for anything marked breaking. A minor that breaks something we use moves to its own item. `update-library` re-checks this properly; this pass only stops obvious mis-sorts.
- **Reach**: runtime (`scope: runtime` in any manifest of a shipped app or library) or dev-only. Runtime outranks dev at the same severity.

## Phase 3: Plan the items

Sort the groups into items. Risk sets the item count:

1. **Batch item: quick wins.** Every non-breaking group, as one item and one PR, using `update-library` batch mode. When the combined batch passes about 10 packages, split it into a **runtime** batch and a **dev** batch. Then a failing dev-tool bump can't hold back a runtime fix (the same split a grouped Dependabot config uses).
2. **One item per breaking upgrade.** Packages that must move together (a framework and its plugins, a parent and the child it fixes) share one. Order these by worst severity, then reach.
3. **No fix available**: no item by default. List each with the reason and the exposure (is the vulnerable code path reachable from shipped code?). Propose an item only when there is something to do: replace the package, remove it, or a parent upgrade that would clear it.

If everything is non-breaking, the plan is one item. Don't split a safe batch to look thorough, and don't fold a major into it to keep the count down.

## Phase 4: Report and stop

Report in chat:

1. **Headline**: open alerts by severity, runtime versus dev, how many the plan clears, and how many it leaves.
2. **Proposed items**, in the order they should land. For each: title, packages with from → to and route, alerts cleared (count and worst severity, linking each Dependabot alert URL), and a size note. For example:

   | # | Item | Packages | Clears | Breaking? |
   | --- | --- | --- | --- | --- |
   | 1 | Patch runtime deps with open advisories | `axios` 1.18.0 → 1.20.0 (bump), `dompurify` … (bump), `undici@6` … (override) | 85 alerts, 31 high | No |
   | 2 | Upgrade `vite` 6 → 7 | `vite`, `@vitejs/*` | 4 alerts, 2 high | Yes: `<one-line reason>` |

3. **Not fixed by this plan**: the no-fix groups and anything the user's filters skipped, with links.
4. **Existing Dependabot PRs**: each with its link and what happens to it.

Then **stop and ask** which items to go ahead with (AskUserQuestion, multi-select). Nothing is filed or changed before that answer.

## Phase 5: File and run

`ext: create-item`: use `ext.create-item` from `skill begin` if present (how to file the items).

For each approved item:

1. File it with `overbridge item create --tech-debt --title "<title>" --body-file -`. The body is `update-library`'s `TEMPLATE.md` (batch form for the batch item) filled from this audit: packages, versions, routes, advisories fixed. Leave the changelog and breaking-change sections for `update-library` to complete. Write it by the `writing` skill, and read the body back after (`overbridge gh issues <id> --body` / `jira issue view`).
2. Report every item id as a link.

Then run the **first** item in this workspace: invoke `update-library` with its id. That skips item creation and goes through `loop-item`, plan approval included.

The rest can't run here: a workspace holds one branch per repo, and item 1's open PR occupies it. Give the user one prompt per remaining item to paste into Claude in another workspace (`/update-library <id>`). `mcp__overbridge__status {"all": true}` shows which workspaces are free. Don't claim another workspace from here.

## Rules

- Prefer a lockfile refresh over an override, and an override scoped to a major over a bare one.
- Respect the repo's supply-chain policy (release-age, trust, install-script allowlists). Don't loosen any of it to land a fix without asking.
- Don't plan a separate dedupe or exception-cleanup item. `update-library` does both on every item (its Phase 5, step 2), and the batch item's ACs include that step.
- Installs and audits may need registry access. On a timeout, stop and ask the user to restore it; don't retry.
- When the user approves no item, or every approved item runs in other workspaces, wait until nothing is unsaved. Then finish with `mcp__overbridge__cleanup_mark {"reason": "audit done, items filed", "items": "<ids>"}`.
- Never file items or edit files before the user approves.
- Link every alert, PR and item you name.

## Published text

`ext: prose`: use `ext.prose` from `skill begin` if present (rules for the text you publish).

Write every item body by the `writing` skill (`../writing/SKILL.md`). Then read the body back and confirm what landed matches what you sent.
