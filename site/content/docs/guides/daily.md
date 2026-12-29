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
| icebox a workspace until you thaw it | `overbridge icebox <name>`, then `overbridge thaw <name>` |
| restart an agent | `overbridge relaunch <name>` |
| change its model | `overbridge model <name> <model>` |
| run a set of items in order | `/armada` in the orchestrator |

## Look at a page or a recording

`overbridge render page.html --size 800x600` writes a local page to a PNG. `overbridge frames demo.mp4 --at 1,2` takes frames from a video, or one every few seconds with `--every`, and `--crop WxH+X+Y` cuts each one. Both need `bubblewrap`, run with no network and write to the workspace's scratch folder.

{{<demo name="cli-render" />}}

## Next

Start another item as in [the work loop](@/docs/guides/loop.md), or try the [GUI](@/docs/guides/gui.md).

Reference: [finishing and removal](@/docs/reference/manual.md#finishing-and-removal), [cleanup scan](@/docs/reference/manual.md#cleanup-scan), [pausing and relaunching](@/docs/reference/manual.md#pausing-and-relaunching), [CLI](@/docs/reference/cli.md).
