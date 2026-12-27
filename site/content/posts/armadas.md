+++
title = "Introducing Armadas"
description = "Hand overbridge an epic. It starts a workspace for each item that is ready, and the next ones as their blockers land."
date = 2026-12-28

[extra]
hero = "posts/armadas.svg"
hero_alt = "Four work items in dependency order: a schema item unblocks two more, which unblock the last."
docs = "docs/guides/armada.md"
+++

## What you get

- A whole epic or list of tickets runs in dependency order without you starting each one.
- An item takes a workspace only once what it waits on allows: its blockers merged, or in `pr` mode their pull requests open.
- A focus item finishes first while the rest wait.

## How to start

In the orchestrator tab, run `/armada` and name an epic or some tickets. It proposes the dependencies and the mode, and creates nothing until you agree. Follow it with `overbridge armada status <name>`. The watch drives it, so keep `watch.enabled` on.
