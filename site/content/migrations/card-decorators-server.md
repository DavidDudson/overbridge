+++
title = "Run the server for card decorators"
description = "The next major runs card decorators and stage history only in the server."
weight = 1

[extra]
release = "next major"
+++

## Who is affected

You set `OVERBRIDGE_NO_SERVER` and you have `decorators` in the root `config.yml`, or you read stage spans from `overbridge stats export`. You are also affected if a decorator command needs a variable that your sidebar has and the server does not: decorators now run with the server's environment.

## Steps

1. Unset `OVERBRIDGE_NO_SERVER` in your shell profile.
2. Set any variable a decorator command needs in the same shell, then run `overbridge server restart`.
3. Restart your sidebars.

## Check

```sh
overbridge server status
overbridge decorators
```

The server is running, and each card decorator has a recent run.

## Go back

Set `OVERBRIDGE_NO_SERVER` again, unset `OVERBRIDGE_NEXT` (or move from a nightly build back to a stable release), and restart your sidebars in that shell. An open sidebar runs the card decorators again.
