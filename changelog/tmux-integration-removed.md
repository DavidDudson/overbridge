+++
title = "The tmux integration is gone"
description = "overbridge runs no tmux command. The layout, keys, widths and claude commands are removed, and diff focus no longer takes --open."
date = 2026-12-29

[extra]
group = "changed"
breaking = true
docs = "migrations/gui-only.md"
+++

The `tmux-conf` and `mux` config keys are still accepted and do nothing. Review environments cannot be opened, so `review-env` has no effect until they return.
