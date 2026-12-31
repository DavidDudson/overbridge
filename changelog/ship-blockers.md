+++
title = "A blocked pull request is not shipped"
description = "A pull request is not opened, readied or merged while review feedback is open, its base conflicts or a check on its head fails. overbridge fetches the base and tests the merge again first, and refuses what it cannot read. Pushing a fix stays allowed. It stays off until the next major release; turn it on early with OVERBRIDGE_NEXT=1."
date = 2026-12-31

[extra]
group = "changed"
breaking = true
docs = "migrations/ship-blockers.md"
media = "demos/cli-ship-blockers-ba12011f.mp4"
+++
