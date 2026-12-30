+++
title = "Armadas"
description = "Run an epic or a set of tickets as dependency-ordered workspaces."
weight = 3
+++

An armada runs an epic or a set of tickets. Each item gets a workspace once what it waits on allows.

## Create one

In the orchestrator, run `/armada`. It reads the items and their blockers, proposes any missing dependencies and a mode, and creates the armada once you agree.

- `merge` mode: an item starts once its blockers merge.
- `pr` mode: it starts once a blocker's pull request is open, on top of that branch.

## Loop through ready tickets

For tickets that don't depend on each other, queue them as a loop:

```sh
overbridge armada loop web#12 web#15 --at-once 2
```

The next ticket starts when a place frees up: its pull request opens, or its agent is waiting on you. `--at-once` is 1 to 3, and defaults to 1. `overbridge armada pause loop` starts no more.

## Follow and change it

```sh
overbridge armada ls
overbridge armada status <name>
overbridge armada ls --closed
overbridge armada focus <name> <item>
```

`add`, `drop`, `dep`, `retry`, `pause`, `resume` and `rm` change it. A focus item holds the others until it lands. The window's Armada screen sets and clears it too, and marks it lime with the word "focus".

Each card on the Armada screen's graph shows the ticket's repo and priority, its workspace and agent state, steps progress, the pull request with its CI, review and merge state. A value the window does not have is left out. Merged and dropped tickets are hidden from the graph and the list until you press Show done in the header; a finished armada shows them all. The lines show what a ticket waits on. The graph and the list are two panels: drag the divider to resize them (a double-click evens them), press a title to fold one, or maximise one. The window keeps the layout. A card adds "Also after" only for a ticket whose line runs behind another card or that the armada does not list. On the Work screen's graph, a ticket in an armada names the armada and its item state.

The [watch](@/docs/concepts/watch.md) drives it. [`armada.mode` and `armada.max-parallel`](@/docs/reference/configuration.md) set the defaults, and no item starts while the machine is at its ideal workspace count.

Full command list: [manual](@/docs/reference/manual.md#armada).

## Sidebar

On the Armada screen the sidebar lists every armada as a card, in folding sections: Needs you, Running, Paused, Unreadable, Done and Closed. The last two start folded. Click a card to show that armada; right-click it to pause, disband or remove it. Collapsed, the sidebar shows one flag per open armada.

## Summary

Press `s` on the Armada screen, or its Summary button, to see the armada as a whole: steps done, pull requests with their CI and review state, checks run and failed, tokens, time taken and what needs you. A row per ticket opens its workspace, or its finished record once the workspace is removed. A closed armada stays in the list and shows its summary.

## Follow-up tickets

A ticket filed with `overbridge item create` from an armada's workspace joins that armada. It waits on the ticket whose workspace filed it. A sub-item of that ticket waits on what the ticket itself waits on. In the loop it is queued with no dependency.

If the armada has closed, it reopens. If a new armada has taken its name, the filer and the orchestrator are told that the ticket was left out.

{{<demo name="cli-armada-follow-up" />}}

## When it finishes

Once every item has landed, on the default branch or closed as completed, the next pass closes the armada. It leaves the list and the window, its items are free to join another, and the orchestrator gets one notice.

A record stays in `<root>/.overbridge/armada/closed/`: items, outcomes, pull requests and times. `overbridge armada ls --closed` lists them, and `overbridge armada status <name>` shows the last one closed under that name.

A stalled item keeps the armada open, and so does a workspace still frozen by a pause until you resume. The loop queue never closes.

## Priority

```sh
overbridge armada priority <name> 1
```

An armada's priority applies to every ticket in it, and each ticket's own priority is the fraction: `2.4` is armada priority 2, ticket priority 4. Lower goes first. The armada is compared first, so every ticket of a priority 1 armada goes before any ticket of a priority 2 one.

It runs from 1 to 99. An armada with none set, and a workspace in no armada, count as 2. `armada create` takes `--priority` too.

It orders armada starts and thaws, the check queue, CPU priority, memory pressure and the work list.

Where armada and ticket priority are equal, work closer to shipping goes first: a PR in review, then a PR in CI, checks and local review, implementing, planning, and last work not started. It never overrides a priority.

- In the check queue each step is worth five minutes of waiting, so work not started is delayed by 30 minutes at most.
- CPU priority applies it to what a workspace runs besides its agent. A process already running keeps its CPU priority when the work gets closer to shipping.
- Among armadas of one priority, one with frozen work closest to shipping goes first, then the one with the fewest items left.

A change takes effect without a restart, with these limits:

- CPU priority only leans towards the armada order: each armada step is a few nice levels, so a high priority ticket in a later armada can tie with or pass a low one in an earlier armada.
- On Linux a process that is already running cannot be given a higher CPU priority, so raising an armada reaches its CPU share as processes restart.
- While a check queued by an older overbridge waits, the queue ignores armada priority.

Your tickets are never rewritten.

The window's Armada screen shows the armada's priority in its header, with Raise and Lower buttons. Each card shows the effective value of its ticket: `1.2` is armada priority 1, ticket class 2.

## Pause and resume

`overbridge armada pause <name>` starts and thaws nothing more. Running workspaces carry on.

From the next major release a pause also stops the work in flight. Set `OVERBRIDGE_NEXT=1` to turn it on now.

- Each running or PR-open workspace gets a message to commit and stop, then is frozen once its agent is at rest. Nothing is removed.
- The watch wakes none of them for CI, reviews or conflicts.
- `overbridge armada resume <name>` thaws what the pause froze, with a message, within the usual capacity limits.
- A workspace you froze or iceboxed yourself stays as it was.

The GUI offers Pause and Resume in the menu of an armada's head in the workspace list, in the palette and on the Armada screen. A workspace the pause froze reads "armada paused".

## Disband or remove

Right-click an armada's head, its flag in the collapsed sidebar or its card on the Armada screen. Both choices ask first.

- **Disband** drops the grouping and keeps the workspaces (`overbridge armada rm <name>`). Paused or blocked ones carry on.
- **Remove** also removes its unlanded workspaces (`overbridge armada rm <name> --workspaces`). One with uncommitted or unpushed work, one you iceboxed or blocked yourself, and admin and review workspaces stay, and pull requests stay open.

No pause only holds new starts: an armada left unpaused keeps starting unblocked items.
