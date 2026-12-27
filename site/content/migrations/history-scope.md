+++
title = "The history tool answers for one workspace"
description = "On the next major, the agent history tool returns the calling workspace unless asked for all."
weight = 2

[extra]
release = "next major"
+++

## Who is affected

You have a skill, extension or prompt that calls the `history` MCP tool without `all`, `by`, `ws` or `idle` and expects every workspace. The `overbridge history` command does not change.

## Steps

Pass `all` to the tool where you need every workspace. A call that sets `by`, `ws`, `idle` or `all` keeps its current rows. Outside a workspace, a call that sets none of them is refused.

## Check

In a workspace started with `OVERBRIDGE_NEXT=1`, call the tool with and without `all`. Only the call with `all` lists other workspaces.

## Go back

Unset `OVERBRIDGE_NEXT`, or move from a nightly build back to a stable release.
