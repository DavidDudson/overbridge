---
name: loop-tech-debt
description: Turn a described tech-debt problem into a tracked, shipped fix. File a tech-debt work item (GitHub issue or Jira ticket, under the repo's tech-debt container), then drive it end to end with loop-item. Use when the user describes a code or quality problem they want fixed and tracked ("there's tech debt in X, fix it and track it", "file a tech-debt item for this and do it", "loop tech debt", "clean this up under an item").
requires: gh-stack
---

# Loop tech debt

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

> Prerequisite: the `gh-stack` skill. Run `overbridge prereqs` first; if it fails, stop and tell the user to install it.

Take a free-text problem statement, file it as a tech-debt item, then run the full lifecycle:

```
file tech-debt item (under the tech-debt container)  →  loop-item
```

This skill frames and files the item. It does not reimplement start, plan or PR logic: `loop-item` does that.

## Extensions

Extension files can add to this skill without changing it. At each step marked `ext: <phase>`, run `overbridge skill begin loop-tech-debt --phase create-item` once, before the first step (it also checks prereqs and returns the workspace, claims and config). `ext.<phase>` in its JSON is that phase's text, left out when empty: follow it at the step as well as this skill. If `ok` is false, report `error` and stop; run `next` only to show the cause. Where
the two conflict, the extension wins. Its phases: `create-item`.

## Guard: only inside a workspace

```sh
echo $OVERBRIDGE_NAME
overbridge config check
overbridge config get project-management.name
```

If `OVERBRIDGE_NAME` is empty, **stop**: this must run from a Claude session inside an overbridge workspace. Do not file an item or `cd` anywhere. Name the current directory and say so.

If `project-management` is unset or `config check` fails, stop and say what is missing. `overbridge item create` needs a provider.

## Arguments

The **problem description**, as free text. Ask what the tech-debt problem is if none is given.

## Phase 1: Scope the problem

Investigate briefly so the item is concrete and the fix well framed:

- Locate the affected code. Use the Explore agent with `model: "sonnet"` for broad searches. No branch is claimed yet, so read the default branch rather than whatever the workspace has checked out: `git fetch origin`, then `git grep <pattern> origin/<default>` and `git show origin/<default>:<path>`. Hand those commands to the Explore agent too.
- Summarise **what** the debt is, **why** it is a problem, and a rough **fix approach**.
- Draft the item body with lettered acceptance criteria (`**A.**`, `**B.**`) and numbered sub-criteria where one criterion has several rules. Every criterion must be something a test, a command or a look at the running app can confirm.
- Size it from what you found. If the investigation could not bound the work, the item needs `scope-item` before it is filed.

Keep it tight: this is framing, not the implementation. The detailed plan happens inside `loop-item`.

File it without asking. The one exception is an item the investigation could not bound: run `scope-item` first, and on `SPLIT` or `CLARIFY` stop and wait.

Check what this workspace holds before filing (`overbridge status`), per the `workspace` skill's affinity table (`../workspace/items.md` from this skill's folder):

- A `task/` claim with no PR, or no claim: file the item and run it here. `loop-item` re-binds a `task/` workspace to the item, so nothing is left filed with nowhere to work.
- A claim with an open PR, or local work: the item runs in its own workspace. File it, then give `overbridge start <repo> <id>` instead of running `loop-item` here. If the item stacks on this PR (it builds on it), run it here as a new layer with `gh stack add` instead. Ask once only when it could go either way.

## Phase 2: File the item

`ext: create-item`: use `ext.create-item` from `skill begin` if present (how to file the item).

Run the humanizer pass over the body first, if the `humanizer` skill is installed.

```sh
overbridge item create --tech-debt --title "<title>" --body-file - <<'EOF'
<the filled body>
EOF
```

`--tech-debt` files it under the container named by `project-management.tech-debt` in `overbridge.yml`: a parent item id, or `label:<name>` to tag it instead. With that key unset the item is filed with no parent: tell the user, and offer to set the key. Never file a stray tech-debt item by hand with `gh issue create`.

Add `--label` only where the repo's convention asks for it.

The command prints `{id,title,url}`. Report the id, title and URL as a link. Read the item back (`gh issue view <id>` or `jira issue view <id>`, per `project-management.name`) and confirm the body landed as sent. A write can silently drop a section.

## Phase 3: Run the item

Invoke **`loop-item`** with the new id.

That handles: scope gate → plan (the user approves it) → implement → self-review → ship-pr → the watch, stopping only at the scope gate and plan approval (plan approval is skipped when `loop.approve` is `auto`).

## Rules

- Always file through `overbridge item create --tech-debt`. Never create a stray tech-debt item.
- The Phase 1 investigation is a measurement, not a guess.
- Delegate the lifecycle to `loop-item`.
- Do not ask before filing or before coding. The only stop is the scope gate (`SPLIT` or `CLARIFY`).
- Commit messages and code comments are exempt from the humanizer pass.
