+++
title = "Recording demos"
description = "Record a GUI or terminal demo from stub data and embed it."
weight = 90
+++

Every new feature gets a short demo. A demo is a script in `demos/` that plays against stub data, so no real repository, prompt or token is on screen. Recording needs Linux and the dev shell.

## A GUI demo

{{<demo name="gui-palette" />}}

## A terminal demo

{{<demo name="cli-workspaces" />}}

## Make one

1. Copy `demos/gui-palette.sh` or `demos/cli-workspaces.sh`. Set `kind`, a one line `description` and `play`, which uses `run`, `type_text`, `press` (`wtype` arguments) and `pause`. A GUI demo also sets `scenario`.
2. Record it with `just demo-gui <name>` or `just demo-tui <name>`, and watch the file in `site/static/demos/`.
3. Upload it with `just demo-publish <name>`. Agents run this without asking.
4. Commit `site/demos/<name>.toml` and embed it with the `demo` component, as this page does.

## Storage

Media is never committed. It is kept as assets of the `demos` release, named by content hash, at most 5 MiB a file. The site build downloads each file and checks its hash.

The site plays demos as muted video with controls, and never starts them by itself. For a GitHub release or a README, which cannot embed that, `just demo-gif <name>` writes a GIF to `target/demos/`; give it the demo's description as alt text.
