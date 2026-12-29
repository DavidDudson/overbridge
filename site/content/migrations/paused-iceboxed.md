+++
title = "Paused and iceboxed are two things"
description = "On the next major, pause replaces the old icebox names for workspaces that resume by themselves, and a dead trigger leaves a workspace iceboxed."
weight = 2

[extra]
release = "next major"
+++

## Who is affected

You script `overbridge icebox --wait-inbox` or `overbridge wait --icebox`, set `check-wake.icebox-after-minutes`, or rely on a workspace waking when what it waits for can no longer happen.

A paused workspace resumes by itself. An iceboxed one stays until you thaw it.

## Steps

| Old | New |
| --- | --- |
| `overbridge icebox <name> --wait-inbox` | `overbridge pause <name>` |
| `overbridge wait ... --icebox` | `overbridge wait ... --pause` |
| `check-wake.icebox-after-minutes` | `check-wake.pause-after-minutes` |

A workspace whose blocker was removed or closed unmerged, or whose waits can never be met, is no longer woken. `overbridge status` shows why it is iceboxed. Run `overbridge thaw <name>` to carry on.

Stored records need no change.

## Check

With `OVERBRIDGE_NEXT=1`, run `overbridge config check` and your scripts. Each old name is refused with the new one.

## Go back

Unset `OVERBRIDGE_NEXT`, or move from a nightly build back to a stable release. The new names keep working there. Run `overbridge thaw <name>` for a workspace that was left iceboxed.
