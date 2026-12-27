+++
title = "Zero-comments mode became approval settings"
description = "agent.approvals replaces agent.zero-comments and the start flags."
weight = 5

[extra]
release = "5.0.0"
+++

## Who is affected

You set `agent.zero-comments`, or pass `--zero-comments` or `--no-zero-comments` to `overbridge start`.

## Steps

1. Remove `zero-comments` and the flags.
2. Set what needs your approval in the root `config.yml`. Only `comments` is on by default, so turn the others on if you relied on zero-comments mode to hold them back:

   ```yaml
   defaults:
     agent:
       approvals:
         agent-files: true
         readmes: true
         docs: true
         comments: true
   ```

3. Relaunch open workspaces.

## Check

`overbridge ship prepare` in a workspace prints the `approvals` in force.

## Go back

Install the release before 5.0.0 and restore your old keys.
