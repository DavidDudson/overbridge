+++
title = "Cleanup and daily use"
weight = 3
+++

## Finish a workspace

- **Merge.** When every pull request a workspace claims has merged, it is removed without a key press, unless it holds unsaved work.
- **Cleanup.** **Clean up** in the More menu shows when at least one pull request is open, every other claimed branch's is merged, and nothing is uncommitted or unpushed. Press it twice within five seconds.
- **End the session.** `/exit` or Ctrl-D in a workspace's Claude removes it the same way. With unsaved work it stays, marked `ended · unsaved work`.
- **Sweep.** `overbridge cleanup` reports what each workspace and orphan folder is fit for and removes nothing. The `/cleanup` skill, in the orchestrator, removes the safe ones once you confirm.

## Day to day

| To | Do |
|---|---|
| see every workspace | `overbridge status --all` |
| switch workspaces | `Alt-1` to `Alt-9` |
| nudge unfinished workspaces | `/whip` in the orchestrator |
| pause a workspace until a check, review, CI or blocker event | `overbridge pause <name>` |
| start a finished workspace again, same conversation | **Start again** on its Finished page, or `overbridge restart <name> --at <ms>` (the `at` in `.overbridge/outcomes/<name>.json`) |
| icebox a workspace until you thaw it | `overbridge icebox <name>`, then `overbridge thaw <name>` |
| restart an agent | `overbridge relaunch <name>` |
| change its model | `overbridge model <name> <model>` |
| run a set of items in order | `/armada` in the orchestrator |

## Spend less on planning when usage is high

Planning, spikes and design gain most from a high effort, which also uses your limits fastest. A `planning` role in the root `config.yml` sets the effort for those runs from how full the limits are:

```yaml
agent-roles:
  planning:
    model: opus
    effort: high
    high-usage:
      at: 75
      effort: medium
```

A workspace started for an item or with `overbridge start --task` is a planning run, and so is any agent started while its phase is `plan`. It starts on `high` while both the 5-hour and weekly limits are below 75%, and on `medium` once either reaches it. `overbridge model <workspace>` and the window's model picker say which effort was chosen and why. A model or effort you set on the workspace still wins.

## Look at a page or a recording

`overbridge render page.html --size 800x600` writes a local page to a PNG. `overbridge frames demo.mp4 --at 1,2` takes frames from a video, or one every few seconds with `--every`, and `--crop WxH+X+Y` cuts each one. Both need `bubblewrap`, run with no network and write to the workspace's scratch folder.

{{<demo name="cli-render" />}}

## Next

Start another item as in [the work loop](@/docs/guides/loop.md), or try the [GUI](@/docs/guides/gui.md).

Reference: [finishing and removal](@/docs/reference/manual.md#finishing-and-removal), [cleanup scan](@/docs/reference/manual.md#cleanup-scan), [pausing and relaunching](@/docs/reference/manual.md#pausing-and-relaunching), [CLI](@/docs/reference/cli.md).
