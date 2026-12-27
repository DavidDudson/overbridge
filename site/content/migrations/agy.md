+++
title = "Claude Code is the only agent"
description = "The agy agent and --agent agy are rejected."
weight = 6

[extra]
release = "2.13.0"
+++

## Who is affected

Your config or commands set `agent: agy` or `--agent agy`, or you still have a workspace made for agy.

## Steps

1. Remove the `agent` key, or set it to `claude`.
2. Remove each agy workspace with `overbridge rm <name>`, after you push its work.

## Check

`overbridge status --all` lists your workspaces, and each one you launch starts Claude Code.

## Go back

Install the release before 2.13.0.
