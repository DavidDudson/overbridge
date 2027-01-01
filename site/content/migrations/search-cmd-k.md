+++
title = "Cmd-K opens search on macOS"
description = "From the next major release, a bindings.gui chord on super-k is refused on macOS, where it opens search."
weight = 2

[extra]
release = "next major"
+++

Off until the next major release. Turn it on early with `OVERBRIDGE_NEXT=1`.

## Who is affected

You use the window on macOS and a `bindings.gui` entry binds `super-k`. Until the next major release your binding keeps the chord, and `Ctrl-K` opens search.

## Steps

1. Move the `bindings.gui` entry to another chord.

## Check

`overbridge config check` accepts the config.

## Go back

Unset `OVERBRIDGE_NEXT`, or install the last release before the next major with `overbridge upgrade <version>`.
