+++
title = "The Working group is now Burning Tokens"
description = "The workspace group and status for a working agent have a new name."
weight = 7

[extra]
release = "3.0.0"
+++

## Who is affected

You have scripts or habits that look for the `working` status or the Working group. Waiting on a local check now reads as waiting on checks, and waiting on CI as waiting on CI.

## Steps

Look for `burning tokens` instead. In anything that reads group keys, use `burning-tokens`.

## Check

Start an agent and look at its card. It reads `burning tokens` while the agent works.

## Go back

Install the release before 3.0.0 with `overbridge upgrade <version>`.
