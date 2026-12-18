---
name: audit-arch
description: Audit a crate or a whole project for architectural issues: layering and dependency direction, god crates, import cycles, public-surface and fan-out growth, leaky types, error and async boundaries, feature hygiene and build cost. Reads the repo's own architecture gates first, adds the judgement checks they cannot make, and reports a ranked plan of tech-debt items. Use for "audit the architecture", "audit this crate", "is this crate too big", "find architectural debt".
---

# Audit arch

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

Find where the structure is wrong, rank it, and turn the worst of it into tracked items:

```
scope → mechanical evidence → judgement checks → ranked report  [STOP: user approves]
  → file items → loop-tech-debt <item> (one per finding group)
```

This audits the code as it stands. A diff is reviewed by `mob-review`; do not repeat its per-change rules here. The fixes belong to `loop-tech-debt` and `loop-item`; do not make them in this run.

## Arguments

Free text: a crate name or path (`ob-gh`, `crates/obd`), `project` (every crate), or a focus (`layering`, `async`, `errors`, `build cost`). Default: `project`, all focuses. A named crate still reads its neighbours: its callers and dependencies are part of its architecture.

## Guard

Read from `origin/<default>`, not the working branch: `git fetch origin`, then `git show origin/<default>:<path>`. The audit only reads. Filing items (the last step) needs a workspace (`echo $OVERBRIDGE_NAME`) and `project-management` in `overbridge.yml`; without them, report only and say so.

## Step 1: Mechanical evidence

Run what the repo already enforces, so the report starts from facts and does not restate what CI blocks. Run each as its own `overbridge check <repo> -- <cmd>`, on a default-branch scratch tree (`overbridge scratch-tree <repo> origin/<default>`) so the numbers match what the Guard reads; if you measure the working branch instead, name its branch and SHA in the report. A tool that is not installed (`cargo-machete`, `cargo-deny`) is skipped and listed under "not checked".

- **Layer map and ceilings:** `cargo xtask arch --report` when `arch/arch.toml` exists (layer violations, fan-out, module cycles, pub budget, trait size, file lines). Read the ceilings in `arch/arch.toml`: a ceiling near its count is a crate about to grow past its job.
- **Dependency graph:** `cargo metadata --format-version 1 --no-deps` for each member's workspace dependencies (fan-out) and dependents (fan-in). A crate with high fan-in and high fan-out is a hub.
- **Duplicates and weight:** `cargo tree -d`, `cargo deny check bans`, and the budget table (`cargo xtask budget`) when configured.
- **Unused dependencies:** `cargo machete --with-metadata`.
- **Lint pressure:** the `[workspace.lints]` ratchet comments in `Cargo.toml`; a lint held back for a crate points at its debt.
- **Largest files and functions:** list the crate's source files with the Glob tool and read line counts from `arch/arch.toml` ceilings or `wc -l <files>` as its own check; top ten.

No Rust workspace: use the ecosystem's equivalent (`madge --circular`, `pnpm why`, module-graph tooling) and say which.

## Step 2: Judgement checks

For each crate in scope, read its `lib.rs` (or entry file), its manifest and its public items, and answer these. A `no` is a finding only with evidence: a path and line, a count, or a caller list.

1. **One job.** Can the crate's job be said in one sentence without "and"? Two clusters of modules that never touch each other are two crates.
2. **Right layer.** Does the layer map describe the crate's role, or does the crate sit low only because it was convenient to depend on? A crate depended on by many layers that holds policy is mis-layered.
3. **Direction.** Does a lower layer know a higher layer's vocabulary (route names, command names, one app's state shape)?
4. **Hub or god crate.** Fan-in plus fan-out in the top five, public items above the median, files over the line ceiling.
5. **Leaky surface.** Do public signatures name a dependency's types, expose `Arc<Mutex<_>>`, or hand out fields with invariants?
6. **Error boundary.** Does the crate return its own typed error to callers, or `anyhow`/`String`? Does each wrapping keep the cause?
7. **Pure core, thin shell.** Is decision logic reachable from a unit test with injected fakes, or does it sit beside process, network and file calls?
8. **Async and ownership boundaries.** Who owns each spawned task and when does it stop? Where do blocking calls cross into async code? Are channels bounded?
9. **Features and optional deps.** Are features additive? Does a default feature pull a heavy dependency for one command?
10. **Duplicated concepts.** The same type, parser or table defined in two crates, or two crates each wrapping the same external API.
11. **Test seams.** Are clock, filesystem, process and network injected, or global?
12. **Build cost.** Does the crate pull proc-macros or large dependencies that only one small module uses? Does it sit on the critical path of the clean-check time?

Keep a finding only when it names a concrete change (move X to crate Y, split at module Z, replace type A with B). "Could be cleaner" is not a finding.

## Step 3: Report

One table, ranked by **impact** (how many crates or callers it affects, how likely it is to cause a bug) over **cost** (files touched, risk), highest first:

| # | Finding | Crate(s) | Evidence | Impact | Cost | Suggested change |
|---|---|---|---|---|---|---|

Under it: what the mechanical gates already cover and pass (one line each), what was not checked and why, and a proposed grouping into items. Group by one fix, not one finding: ten leaks fixed by one newtype are one item. Cap the proposal at eight items; list the rest as "also seen".

Link every cited file and line (`path:line`) and say whether it is on `origin/<default>`.

**Stop here.** Ask with the `AskUserQuestion` tool which items to file. Never file without the answer.

## Step 4: File and hand off

For each approved item, run `loop-tech-debt` with the finding group as its description and the evidence table rows as its body. Tell the user which items were filed and that each runs in its own workspace.

## Rules

- **Evidence over taste.** Every finding carries a count, a path or a caller list. Drop the ones that do not.
- **Do not duplicate CI.** A violation `cargo xtask arch` already fails is listed once under "gates", not as a finding.
- **Do not weaken a ceiling or add an `ignoreIssues` entry** to make a finding disappear; the fix lowers the number.
- **Read-only.** No branch, commit or edit before the user approves the items.
