---
name: audit-arch
description: 'Audit a crate or project for architectural debt and report a ranked plan. Use for "audit the architecture", "is this crate too big".'
disable-model-invocation: true
---

# Audit arch

Find where the structure is wrong, rank it, and turn the worst of it into tracked items:

```
scope → mechanical evidence → judgement checks → ranked report  [STOP: user approves]
  → file items → loop-item --tech-debt (one per finding group)
```

This audits the code as it stands. `mob-review` reviews diffs; don't repeat its per-change rules. Don't make fixes in this run; they belong to `loop-item --tech-debt`.

## Arguments

Free text: a crate name or path (`ob-provider-github-run`, `crates/obd`), `project` (every crate), or a focus (`layering`, `async`, `errors`, `build cost`). Default: `project`, all focuses. For a named crate, also read its callers and dependencies: they are part of its architecture.

## Guard

Read from `origin/<default>`, not the working branch: `git fetch origin`, then `git show origin/<default>:<path>`. The audit only reads. Filing items needs a workspace (`echo $OVERBRIDGE_NAME`) and `project-management` in `overbridge.yml`; without them, report only and say so.

## Step 1: Mechanical evidence

Run what the repo already enforces, so the report starts from facts. Run each as its own `overbridge check <repo> -- <cmd>`. Run it on a default-branch scratch tree (`overbridge scratch-tree <repo> origin/<default>`), so the numbers match the Guard. If you measure the working branch instead, name its branch and SHA in the report. Skip a tool that is not installed (`cargo-machete`, `cargo-deny`) and list it under "not checked".

- **Layer map:** `cargo xtask arch --report` when `arch/arch.toml` exists (each crate's layer and workspace dependencies).
- **Dependency graph:** `cargo metadata --format-version 1 --no-deps` for each member's workspace dependencies (fan-out) and dependents (fan-in). A crate with high fan-in and high fan-out is a hub.
- **Duplicates and weight:** `cargo tree -d`, `cargo deny check bans`, and the budget table (`cargo xtask budget`) when configured.
- **Unused dependencies:** `cargo machete --with-metadata`.
- **Lint pressure:** the `[workspace.lints]` ratchet comments in `Cargo.toml`; a lint held back for a crate points at its debt.
- **Largest files and functions:** top ten; list source files with Glob, count lines with `wc -l <files>` as its own check.

No Rust workspace: use the ecosystem's equivalent (`madge --circular`, `pnpm why`, module-graph tooling) and say which.

## Step 2: Judgement checks

For each crate in scope, read its `lib.rs` (or entry file), its manifest and its public items, and answer these. A `no` is a finding only with evidence: a path and line, a count, or a caller list.

1. **One job.** Can the crate's job be said in one sentence without "and"? Two clusters of modules that never touch each other are two crates.
2. **Right layer.** Does the layer map describe the crate's role, or does the crate sit low only because it was convenient to depend on? A crate depended on by many layers that holds policy is mis-layered.
3. **Direction.** Does a lower layer know a higher layer's vocabulary (route names, command names, one app's state shape)?
4. **Hub or god crate.** Fan-in plus fan-out in the top five, public items above the median, files among the ten largest.
5. **Leaky surface.** Do public signatures name a dependency's types, expose `Arc<Mutex<_>>`, or hand out fields with invariants?
6. **Error boundary.** Does the crate return its own typed error to callers, or `anyhow`/`String`? Does each wrapping keep the cause?
7. **Pure core, thin shell.** Is decision logic reachable from a unit test with injected fakes, or does it sit beside process, network and file calls?
8. **Async and ownership boundaries.** Who owns each spawned task and when does it stop? Where do blocking calls cross into async code? Are channels bounded?
9. **Features and optional deps.** Are features additive? Does a default feature pull a heavy dependency for one command?
10. **Duplicated concepts.** The same type, parser or table defined in two crates, or two crates each wrapping the same external API.
11. **Test seams.** Are clock, filesystem, process and network injected, or global?
12. **Build cost.** Does the crate pull proc-macros or large dependencies that only one small module uses? Does it sit on the critical path of the clean-check time?

Keep a finding only if it names a concrete change (move X to crate Y, split at module Z, replace type A with B). "Could be cleaner" is not a finding.

## Step 3: Report

Give one table, ranked by **impact** over **cost**, highest first. Impact is how many crates or callers it affects, and how likely it is to cause a bug. Cost is files touched and risk:

| # | Finding | Crate(s) | Evidence | Impact | Cost | Suggested change |
|---|---|---|---|---|---|---|

Under the table, give what the mechanical gates cover and pass (one line each). Add what was not checked and why. Add a proposed grouping into items, by fix, not by finding: ten leaks fixed by one newtype are one item. Cap the proposal at eight items; list the rest as "also seen".

Link every cited file and line (`path:line`) and say whether it is on `origin/<default>`.

**Stop here.** Ask with the `AskUserQuestion` tool which items to file. Never file without the answer.

## Step 4: File and hand off

For each approved item, run `loop-item --tech-debt`: description is the finding group, body is its evidence table rows. Tell the user which items were filed and that each runs in its own workspace.

## Rules

- Every finding carries a count, a path or a caller list. Drop the ones that do not.
- List a violation that `cargo xtask arch` already fails once under "gates", not as a finding.
- Don't weaken a ceiling or add an `ignoreIssues` entry to make a finding disappear; the fix lowers the number.
- No branch, commit or edit before the user approves the items.
