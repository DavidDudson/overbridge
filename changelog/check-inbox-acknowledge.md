+++
title = "A check waits for your messages"
description = "overbridge check does not start while the workspace has a message to acknowledge, and lists each one with how to acknowledge it, so an agent acts on a new instruction before it spends time checking the old plan. A check already queued or running is not cancelled. It stays off until the next major release; turn it on early with OVERBRIDGE_NEXT=1."
date = 2026-12-31

[extra]
group = "changed"
breaking = true
docs = "migrations/check-inbox-acknowledge.md"
media = "demos/cli-check-inbox-a91c0323.mp4"
+++
