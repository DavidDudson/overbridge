+++
title = "GUI development"
weight = 5
+++

Develop `ob-gui` against canned data, so visual changes show in seconds without touching a real workspace. Run everything inside `nix develop` (or `nix run .#gui-dev` for a packaged window).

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
| `waiting`, `ci-failing` | agents waiting for input; failing, conflicting and merged PRs |
| `errors`, `old-server`, `offline` | 500 replies, 404 views, a dropped connection |
| `action-fails` | views load, an action fails |
| `groups`, `headers` | one workspace per workspace-list group; one per pane header case |
| `requests`, `vacant` | open requests; no workspace and a work list |
| `restoring`, `orchestrator`, `finished` | agents still attaching; the orchestrator; the Finished screen |

Scenarios don't set the window size; `just gui-shot <scenario> 800x600` renders a narrow one.

## Against the real daemon

```sh
just gui-dev-live
```

Builds `obd` and `ob-gui`, then runs the real `obd` on a throwaway root under `/tmp` with its own socket. The root is seeded from `proto/fixtures/gui-input/gui-sidebar.full.json` (two workspaces, their agent and turn files). A `gh` shim on PATH answers reads with an empty list and refuses writes, and the daemon runs with a clean environment, so nothing of yours is read or changed. The root is removed when the window closes. The pane views that need caches or a request store (PRs, requests, proposals, review) are empty here: use the stub for those. There is no session host, so terminal panes cannot attach.

## Theme

`just gui-dev` sets `OB_GUI_THEME=target/gui-dev/theme.json` and `OB_GUI_THEME_WATCH=1`. Save a token colour in that file and the window redraws. A bad file is reported on stderr and the current theme stays. Open the palette's `Gallery` entry to see every token, each WCAG contrast floor with its ratio now, and the render count against the limit of 30 idle renders.

## Screenshots

```sh
just gui-shot full            # target/gui-shots/full.png at 1280x720
just gui-shots                # every scenario
just gui-golden               # compare full, empty, many and waiting with test/gui-golden
just gui-golden-bless         # accept new pixels; say why in the PR
```

An agent captures and compares with the same script through `overbridge`, after `cargo build -p ob-gui`:

```sh
overbridge shot gui many --size 800x600                  # prints the PNG's path in the scratch folder
overbridge shot diff before.png after.png                # identical, or the changed region
```

A shot runs the window in a headless `cage` compositor on Mesa's lavapipe, so it needs no GPU and the same scene gives the same bytes. The dev shell sets `OB_GUI_ICD` to lavapipe; outside it the script falls back to `/run/opengl-driver`. Goldens are a local check: a Mesa upgrade can move pixels, so CI does not run them.

## Pointer and keyboard input

`GUI_SHOT_STEPS` names a step file. Its steps play against the window inside the headless compositor before the picture is
taken, which then shows the cursor. Your own display and input devices are not used.

```sh
cargo build -p ob-gui -p ob-gui-drive
GUI_SHOT_STEPS=hover.steps .github/scripts/gui-shot.sh full target/gui-shots/hover.png
```

| step | does |
|---|---|
| `move X Y` | travels the pointer to a window pixel |
| `click`, `click right`, `click middle` | presses and releases where the pointer is |
| `drag X Y` | holds the left button and travels |
| `scroll N` | turns the wheel `N` notches, negative up |
| `type text` | types the rest of the line |
| `key ctrl+shift+p` | presses a chord: `ctrl`, `shift`, `alt`, `logo`, then an XKB key name such as `Return` |
| `shot name` | writes `name.png` beside the output picture |
| `wait N` | holds the picture for `N` milliseconds, so a viewer can read it |

A line that starts with `#` is a comment. Each step ends once the window has stopped drawing. A `move` or `drag` also waits long enough for a hover popover to open. A focused text field redraws as its cursor blinks, so a step that does nothing there can still pass. A click, drag, scroll, text or key
step that draws nothing fails the run after 10 seconds, and names its line.

## Record a flow

A flow file under `test/gui-flows` is a step file with a scenario and a window size at the top:

```text
scenario full
size 1280x720

move 420 18
click
wait 800
```

```sh
just gui-record tour      # test/gui-flows/tour.flow
```

It writes three files under `target/gui-flows/`: `tour.mp4` (H.264, which the site plays), `tour.gif` and `tour.png` (the poster, the last frame). The window runs headless on lavapipe from the stub only, so it needs no GPU or display.

| header line | default | does |
|---|---|---|
| `scenario NAME` | required | the stub scenario |
| `size WxH` | required | the window size, both even |
| `gif-fps N` | 10 | the GIF's frame rate |
| `gif-width N` | 800 | the GIF's width in pixels |
| `gif-max-bytes N` | 5242880 (5 MiB) | the GIF's size limit; the command fails over it |

A step that fails fails the command, names the step's line and text, and keeps the last frame as `tour-failed.png`.

## Limits

- Diff panes are rebuilt on a theme reload, and terminal panes keep their colours until reopened.
- The stub diff is small, so large diffs are not covered.
