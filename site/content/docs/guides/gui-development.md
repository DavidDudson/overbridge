+++
title = "GUI development"
weight = 5
+++

Develop `ob-gui` against canned data, so a visual change shows in seconds and no real workspace is touched. Run everything inside `nix develop` (or `nix run .#gui-dev` for a packaged window).

## Run the window

```sh
just gui-dev            # the "full" scenario; rebuilds and relaunches on every save
just gui-dev many       # any scenario: `just gui-scenarios` lists them
just gui-run waiting    # one build, no watcher
```

`OB_GUI_STUB=<scenario>` (or `--demo`) starts an in-process stub daemon on a private socket. It never reads your repos, runs `gh` or talks to your server. The palette (`ctrl-k`) has a `Scenario: <name>` entry per scenario and switches it without a restart.

| Scenario | Shows |
|---|---|
| `full`, `empty`, `many` | the fixture set, nothing, 80 workspaces |
| `long`, `unicode` | long titles and goals, wide and combining text |
| `waiting`, `ci-failing` | agents waiting for input, failing and merged PRs |
| `errors`, `old-server`, `offline` | 500 replies, 404 views, a dropped connection |

Window size is the window's own; `just gui-shot <scenario> 800x600` renders a narrow one.

## Against the real daemon

```sh
just gui-dev-live
```

Builds `obd` and `ob-gui`, then runs the real `obd` on a throwaway root under `/tmp` with its own socket. The root is seeded from the sidebar fixture (two workspaces, their agent and turn files). A `gh` shim on PATH answers reads with an empty list and refuses writes, and the daemon runs with a clean environment, so nothing of yours is read or changed. The root is removed when the window closes. The pane views that need caches or a request store (PRs, requests, proposals, review) are empty here: use the stub for those. There is no tmux or session host, so terminal panes cannot attach.

## Theme

`just gui-dev` sets `OB_GUI_THEME=target/gui-dev/theme.json` and `OB_GUI_THEME_WATCH=1`. Save a token colour in that file and the window redraws. A bad file keeps the theme in use and prints why on stderr. Open the palette's `Gallery` entry to see every token, each WCAG contrast floor with its ratio now, and the render count against the limit of 30 idle renders.

GPUI does not read the desktop's reduced-motion setting on Linux. `OB_GUI_REDUCE_MOTION=1` holds every animation still.

## Screenshots

```sh
just gui-shot full            # target/gui-shots/full.png at 1280x720
just gui-shots                # every golden scenario
just gui-golden               # compare with test/gui-golden
just gui-golden-bless         # accept new pixels; say why in the PR
```

A shot runs the window in a headless `cage` compositor on Mesa's lavapipe, so it needs no GPU and the same scene gives the same bytes. The dev shell sets `OB_GUI_ICD` to lavapipe; outside it the script falls back to `/run/opengl-driver`. Goldens are a local check: a Mesa upgrade can move pixels, so CI does not run them.

## Limits

- Diff panes are rebuilt on a theme reload, and terminal panes keep their colours until reopened.
- No scenario serves a diff, so large diffs are not covered.
