+++
title = "Stacked submits and auto-merge respect ship blockers"
description = "overbridge gh stack submit will not open or ready a blocked layer, and the watch turns auto-merge off when a blocker appears. Both stay off until the next major release; set OVERBRIDGE_NEXT=1 to turn them on."
date = 2026-12-31

[extra]
group = "changed"
breaking = true
docs = "migrations/ship-blockers.md"
+++
