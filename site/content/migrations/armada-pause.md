+++
title = "Pausing an armada stops its running work"
description = "On the next major, pausing an armada freezes its running and PR-open workspaces until you resume it."
weight = 2

[extra]
release = "next major"
+++

## Who is affected

You pause an armada to hold its new starts while the running workspaces finish.

## Steps

Pause only when the running work should stop too. To let it finish, leave the armada unpaused until it has.

## Check

With `OVERBRIDGE_NEXT=1`, run `overbridge armada pause <name>`. Each agent gets a message to commit and stop, and its workspace is frozen once at rest. `overbridge armada resume <name>` thaws them.

## Go back

Unset `OVERBRIDGE_NEXT`, or move from a nightly build back to a stable release.
