+++
title = "Remove config keys nothing reads"
description = "The next major refuses config keys that have no effect."
weight = 1

[extra]
release = "next major"
+++

## Who is affected

You have any of these in the root `config.yml`: the `logs` block, `timeouts.pass-seconds`, `timeouts.job-seconds`, `timeouts.gh-seconds` or `timeouts.query-seconds`. Or you have `browser.mode: auto` or `browser.idle-close-minutes` there or in a repo's `overbridge.yml`.

## Steps

1. List what you have to remove:

   ```sh
   OVERBRIDGE_NEXT=1 overbridge migrate --dry-run
   ```

2. Delete each listed key. Replace `browser.mode: auto` with `manual`, the default, or delete the line.

## Check

A real `overbridge migrate` records this step as done, so the list is not a check afterwards. In your workspaces folder, this prints nothing once every key is gone:

```sh
grep -nE '^logs:|pass-seconds|job-seconds|gh-seconds|query-seconds|idle-close-minutes|mode: *auto' config.yml */*/overbridge.yml
```

## Go back

Nothing read these keys, so removing them changes no behaviour. To keep them, stay on a stable release. Unset `OVERBRIDGE_NEXT`, or move from a nightly build back to a stable release.
