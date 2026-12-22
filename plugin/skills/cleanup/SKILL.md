---
name: cleanup
description: 'Orchestrator only: report stale workspaces and remove the safe ones once confirmed. Use for "cleanup", "sweep workspaces". `--dry-run` removes nothing.'
disable-model-invocation: true
---

# Cleanup

`overbridge top sweep` removes a workspace only when every claimed branch has a recorded PR that has merged.
This skill covers the rest. `overbridge cleanup` does the checking and decides nothing on its own. You read its
report, ask the user, and run `overbridge rm`.

## Where it runs

The orchestrator: `$OVERBRIDGE_TAB` is set and `$OVERBRIDGE_NAME` is empty. Inside a workspace the guard blocks
`overbridge rm`, so say so and stop.

The orchestrator guard blocks shell loops, command substitution, and `git worktree remove`. You need none of
them: one `overbridge cleanup --json` call does the scan, and removals are `overbridge rm <name>` calls chained
with `;`. Never try to work around the guard.

## Arguments

- `--dry-run`: print the report, ask nothing, remove nothing.

## 1. Scan

```sh
overbridge cleanup --json
```

It fetches every repo and prints one finding per workspace and orphan folder (`ws`, `orphan`, `verdict`, `reason`, `summary`, `blockers`, `repos`, `item`, `named`, `agent`, `problems`; `overbridge cleanup` without `--json` prints the same as a table). It removes nothing. `blockers` is what removing would lose or cut off (`uncommitted`, `unpushed`, `stash`, `stray-files`, `session-active`, `open-proposals`), each with its `repo`. `problems` are reads that failed: a workspace with any is always `keep`. `overbridge cleanup --explain <workspace>` scans one workspace and prints why it is kept, one `kept:` line per reason (an open PR, an unmerged stack layer, an unpushed commit, a live agent), or that nothing holds it back.

## 2. Read the verdicts

| verdict | reason | what it means | what you do |
| --- | --- | --- | --- |
| `remove` | `merged` | every claimed PR has merged and the sweep has not run yet | offer to remove |
| `remove` | `merged-by-item` | no merged PR is recorded for the claimed branch, but a PR that names the item merged from another branch | offer to remove; show that PR's number and branch |
| `remove` | `item-done` | the item is done, no PR is open, and every commit is on a remote branch or in a merged PR | offer to remove |
| `remove` | `task-idle` | a `task/` branch with no PR and no commits, and the session is at rest | offer to remove |
| `remove` | `agent-recommended` | the workspace's agent ended with no PR to ship (split, tickets filed, spike done, duplicate, blocked) and marked it with `overbridge cleanup mark`; `summary` carries its reason and the items it filed | offer to remove; show the reason and the filed items |
| `remove` | `marked` | `top sweep` judged it removable and recorded `markedForRemoval`; no HEAD has moved since. `overbridge status --all` shows it as `marked for removal: <cause>` | offer to remove |
| `remove` | `orphan` | a folder with registered worktrees that state does not list, with nothing unsaved | offer to remove |
| `review` | any of the above | it would be removed, but `blockers` is not empty | list under "review first"; never remove |
| `rebind` | `holds-other-item` | the workspace's own item is done, and it holds an open PR for another item | suggest the move in step 4; never remove |
| `ask` | `never-started` | no PR, no commits, nothing unsaved, session at rest, item not done | ask the user about each one |
| `keep` | `in-progress`, `unreadable` | work in progress, or a read failed | leave it; report `unreadable` ones with their `problems` |

An `agent-recommended` mark clears itself once the agent commits, pushes or opens a PR; marked workspaces with unsaved work stay `review`. `overbridge status --all` shows a live mark as `ready for cleanup: <reason>`.

The CLI's verdict is the most you may do. You may downgrade a `remove` to "review first" when something looks wrong (the
`summary` and the facts disagree, or a PR in `itemPrs` looks unrelated to the workspace). Never upgrade a
`review`, `rebind`, `ask`, or `keep` to a removal.

Stashes belong to the repo, not the worktree, and the scan counts only the ones made on the workspace's branch.
A stash made while detached cannot be matched to a workspace, so it is not counted.

## 3. Report

Print the table form's columns for every finding that is not `keep` (`ws`, `verdict`, `reason`, `summary`), grouped in the order of the table above, with each PR (`repos[].pr`, `itemPrs`) and item (`item`, `named`, with status) linked, then one line saying how many workspaces were kept.

For each "review first" row, say what to look at: the repo and the blocker (`git -C <root>/<ws>/<repo> status`, `git -C <root>/<ws>/<repo> log origin/<default>..HEAD`, `git -C <root>/<ws>/<repo> stash list`, or the stray file names). With `--dry-run`, stop here.

## 4. Confirm and remove

Ask once with `AskUserQuestion`, naming every `remove` workspace in the question. Offer: remove them all, pick
which ones, or remove none. Ask a separate question for the `ask` rows, because only the user knows whether a
workspace that was never started is still wanted. The default for those is to keep them.

Then remove what the user confirmed, in one Bash call:

```sh
overbridge rm ENG-36603; overbridge rm ENG-37729
```

`overbridge rm` handles an orphan the same way as a workspace: it removes the folder's registered worktrees,
prunes them, and deletes the folder. It refuses when a worktree holds uncommitted changes or unpushed commits,
or the folder holds files that are not worktrees. When it refuses, report what it printed and move that
workspace to "review first". Never pass `--force`.

For a `rebind` row, don't remove anything. Tell the user the PR belongs in a workspace named for its own item,
and offer the move:

```sh
overbridge release <repo> --ws <ws>
overbridge start <repo> <the PR's item> --prompt "/pickup #<pr>"
```

Run it only when the user agrees and the row has no blockers. The old workspace then shows up as `item-done` on
the next scan.

## 5. Finish

Run `overbridge branches prune --dry-run`, report what it would delete and what it keeps for unpushed work, then run `overbridge branches prune` for the safe ones (it never touches a claimed branch or unpushed work). Then run `overbridge branches prune --remote` (a dry run) and report how many remote branches it would delete and which it flags for review (no PR, closed, commits after the merge); only the user runs it with `--delete`. Then run `overbridge cleanup` again and report what was removed, what `overbridge rm` refused and why, and what still waits on the user.

## Rules

- Never remove a workspace whose `blockers` is not empty, and never use `overbridge rm --force`.
- Never remove without the user's answer in this run. An earlier yes does not carry over.
- Never use `rm`, `git worktree remove`, or `git worktree prune`. `overbridge rm` does the work of all three and checks for unsaved work first.
- A workspace with `problems` stays. Say which read failed, so the user can retry.
- Orchestration tabs (`@root`) and workspaces already being removed are not in the scan.
