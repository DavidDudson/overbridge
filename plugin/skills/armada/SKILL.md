---
name: armada
description: 'Run an epic or a set of tickets as dependency-ordered workspaces. Use for "start an armada", "run this epic", "work through these tickets in order".'
---

# Run an armada

An armada is a list of work items with the items each one waits on. overbridge starts a workspace for every unblocked item, and the next ones as their blockers allow.

Only the user or the orchestrator manages armadas. Inside a workspace, say that it must be started from the orchestrator tab, and stop.

## 1. Gather the items

- An epic: read its sub-issues and their blocked-by links from the tracker. On GitHub, run `mcp__overbridge__gh_issues {"numbers": ["<n>"], "repo": "<owner>/<repo>", "fields": ["subIssues"]}`, then one call over all the sub-issues with `"fields": ["number", "title", "blockedBy"]`; for Jira, use the Jira tools.
- A list or goal: take the items the user names. File missing tickets only when the user asks.

Note each item's repo, id, title and blockers.

## 2. Propose what is missing

Read the items. Where one plainly needs another's work and no link says so, propose the dependency with a one-line reason. Keep each dependency to a real need: every extra one slows the armada.

## 3. Pick the mode

- `merge`: a blocked item starts once its blockers merge. Every PR targets the default branch.
- `pr`: it starts once a blocker's PR is up, and is based on that branch. How it stacks follows the repo's `stack.style`.

## 4. Agree, then create

Show the items, the dependencies (marking the ones you proposed) and the mode. Ask the user to approve or change them. Only then write the file and create:

```json
{"repo": "app", "items": [
  {"id": "1", "title": "Add the schema"},
  {"id": "2", "title": "Add the endpoint", "after": ["1"]},
  {"id": "7", "title": "Show it", "repo": "web", "after": ["app#2"]}
]}
```

Write it to `<root>/.overbridge/orchestration/plans/<name>.json`, the one folder the orchestrator may write (`<root>` is `$OVERBRIDGE_ROOT`). Then call `mcp__overbridge__armada_create {"name": "<name>", "mode": "<mode>", "file": "<path>"}` with that absolute path and pass on any warning it prints.

## 5. Afterwards

A ticket a member's workspace files with `item_create` joins the armada by itself; its answer says so under `armada`. The armada starts that item, so do not start it, stack it or hand out a prompt for it. Use the `armada_*` tools. `mcp__overbridge__armada_status {"name": "<name>"}` shows where each item is. `armada_add`, `armada_drop` and `armada_dep` change the list, `armada_retry` restarts a stalled item (or skips the wait of one being retried), `armada_focus` finishes one item first (only it and what it waits on start or thaw until it lands, unless none of them can move, when others fill free slots and `armada_status` says why; without an item it clears; `armada_create` takes it as `focus`), `armada_priority` puts one armada's tickets ahead of another's (1 to 99, lower first, 2 when unset; `armada_create` takes it as `priority`; set it only when the user asks), `armada_pause` holds new starts and `armada_resume` releases them. From the next major, a pause also freezes the armada's running and PR-open workspaces, after asking each agent to commit and stop, and the watch wakes none of them; a resume thaws what the pause froze and leaves what was already frozen. The armada named `loop` is the queue the user starts from the GUI: its items wait on nothing, and one that waits on the user holds no place. Once every item lands, a pass closes the armada (never the loop, and not while a pause still holds a workspace frozen): `armada_status` with its name still reads the record, and `armada_ls` with `closed` lists them. The watch drives it; `mcp__overbridge__armada_tick {"name": "<name>"}` runs one pass now. No pass starts or thaws an item while the machine is at its ideal workspace count (`max-workspaces`); `armada_status` says when it is holding.
