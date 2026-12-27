+++
title = "A native window for your fleet"
description = "An optional desktop window shows workspaces, reviews, tickets, checks and performance in one place."
date = 2026-12-25

[extra]
demo = "gui-palette"
docs = "docs/guides/gui.md"
+++

## What you get

- Screens for your workspaces, pull requests, tickets, repos, running apps and the check queue.
- A command palette and keyboard shortcuts for every action.
- A count of what is waiting on you.

## How to start

The window is off by default and tmux stays the default interface. Set `enabled = true` under `[gui]` in `repos.toml` and run `overbridge gui`. The default packages do not include it: build it with `nix build github:DavidDudson/overbridge#gui` or `cargo build --release -p ob-gui`.
