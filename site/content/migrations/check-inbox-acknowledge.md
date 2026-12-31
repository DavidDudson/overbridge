+++
title = "Acknowledge messages before a check"
description = "From the next major release, overbridge check does not start while the workspace has an unacknowledged inbox message."
weight = 2

[extra]
release = "next major"
+++

## Who is affected

You or a script runs `overbridge check` in a workspace whose inbox holds a message to acknowledge. Check results and finished agents need none.

## Steps

Until the next major release this is off. Turn it on early with `OVERBRIDGE_NEXT=1`.

- See the messages with `overbridge inbox ls --json`, which marks nothing. Read an unread one with `overbridge inbox read`; inside an agent session it arrives on its own.
- Run `overbridge inbox ack <id>...`, or `overbridge inbox ack --all`.
- Run the check again. A check already queued or running is not cancelled.

## Check

Run `overbridge inbox push --category info --summary test`, then a check. It is refused and lists the message.

## Go back

Unset `OVERBRIDGE_NEXT` while on a stable release.
