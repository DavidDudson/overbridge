+++
title = "Workspace names are never reused"
description = "A new workspace never takes a name that another workspace or branch holds or held."
weight = 6

[extra]
release = "4.0.0"
+++

## Who is affected

You have scripts that run `overbridge new` or `overbridge admin start` with a name you used before, or that predict the name `overbridge start` gives a workspace.

## Steps

Pass an unused name to `new` and `admin start`. Read the name of a started workspace from `overbridge status --all` instead of predicting it, since it can carry a suffix.

## Check

`overbridge status --all` shows each workspace under its real name.

## Go back

Install the release before 4.0.0 with `overbridge upgrade <version>`.
