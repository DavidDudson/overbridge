+++
title = "Jira workspaces are named for the ticket title"
description = "On the next major, a Jira item's workspace is named for its title instead of its key."
weight = 3

[extra]
release = "next major"
+++

## Who is affected

You use Jira, set no `project-management.workspace`, and have scripts that predict a workspace's name from the ticket key. Existing workspaces keep their names.

## Steps

To keep key names, set `project-management.workspace: "{id}"`. Otherwise read the name of a started workspace from `overbridge status --all`. Claims and branches still use the ticket key.

## Check

With `OVERBRIDGE_NEXT=1`, `overbridge start <repo> <ticket>` prints a name made from the ticket title.

## Go back

Set `project-management.workspace: "{id}"`.
