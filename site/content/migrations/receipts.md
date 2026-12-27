+++
title = "PR screenshots became PR receipts"
description = "overbridge pr screenshots was replaced by overbridge pr receipts."
weight = 4

[extra]
release = "6.0.0"
+++

## Who is affected

You have scripts or skill extensions that run `overbridge pr screenshots`.

## Steps

Run `overbridge pr receipts <repo> <manifest.json>` instead. The manifest lists each thing the pull request has to show. Publishing needs `pr-artifacts: true`.

## Check

`overbridge pr receipts <repo> <manifest.json> --check` reports any missing evidence without publishing.

## Go back

Install the release before 6.0.0 with `overbridge upgrade <version>`.
