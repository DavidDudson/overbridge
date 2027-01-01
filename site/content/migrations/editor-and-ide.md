+++
title = "Editor and IDE choice follows the usual variables"
description = "The next major opens simple edits in VISUAL or EDITOR before hx, and no longer uses EDITOR as the IDE."
weight = 1

[extra]
release = "next major"
+++

## Who is affected

You have `hx` installed with `VISUAL` or `EDITOR` set to another program, or your IDE button runs `EDITOR` because you set no `ide`, `OVERBRIDGE_IDE` or `IDE_EDITOR`.

## Steps

1. To keep `hx` for simple edits, add `editor: hx` to the root `config.yml`.
2. To keep the IDE button, set `IDE_EDITOR` to the command `EDITOR` holds, or set `ide`.

## Check

With `OVERBRIDGE_NEXT=1`, open a file for a simple edit and press the workspace's IDE button. Each opens the program you expect.

## Go back

Unset `OVERBRIDGE_NEXT`, or move from a nightly build back to a stable release.
