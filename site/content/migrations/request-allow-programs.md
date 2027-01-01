+++
title = "Build and test tools leave request.allow"
description = "From the next major release, request.allow and access requests refuse more build, lint and test programs."
weight = 10

[extra]
release = "next major"
+++

Off until the next major release. Turn it on early with `OVERBRIDGE_NEXT=1`.

## Who is affected

Your root `config.yml` has a `request.allow` entry that starts with one of `cypress`, `esbuild`, `eslint`, `karma`, `ng`, `ng-packagr`, `ngc`, `oxlint`, `playwright`, `rollup`, `rspack`, `storybook`, `vite`, `vue-tsc`, `webpack`.

## Steps

1. Remove each such entry from `request.allow`. A config that keeps one does not load, and the guard then blocks tool calls.
2. Run these programs through `overbridge check <repo> -- <command>`.

## Check

`overbridge config check` accepts the config.

## Go back

Unset `OVERBRIDGE_NEXT`, or reinstall your previous release.
