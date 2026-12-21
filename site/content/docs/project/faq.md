+++
title = "Troubleshooting"
weight = 2
+++

## `/pickup` or another skill is unknown

The workspace loaded no plugins. This happens when `overbridge` on your PATH is a wrapper that does not sit under the package folder, as with the Nix `overbridge` package in a home-manager profile. Set `OVERBRIDGE_PACKAGE` to the folder that holds `.claude-plugin/marketplace.json`. See [Environment](@/docs/reference/environment.md).

## The GUI window is blank

Check that `[gui] enabled = true` is set in `repos.toml` and that `OVERBRIDGE_GUI_BIN` or `ob-gui` on PATH is the build you expect. On NixOS the Nix package finds the host GPU driver under `/run/opengl-driver/lib`; a binary built elsewhere will not. If it is still blank, run `ob-gui` from a terminal and read what it prints.

## `overbridge start` or `checkout` refuses

Another workspace claims the branch, the PR or the issue number. `overbridge status --all` shows every claim. Work there, or release it with `overbridge release <repo>` from the workspace that holds it.

## A command is blocked

The [guard](@/docs/concepts/guard.md) refused it. Use the overbridge tool or command it names. If a rule should change, run `overbridge guard propose` rather than working around it.

## The panels look wrong

Use a Nerd Font, ideally a Mono variant, in your terminal.
