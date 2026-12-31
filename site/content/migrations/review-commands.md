+++
title = "Reviews are sent from the window"
description = "Posting, approving, toggling and commenting on a held review happen on the Reviews screen, not as typed commands."
weight = 3

[extra]
release = "next major"
+++

## Who is affected

You run `overbridge review post`, `approve`, `toggle`, `draft` or `summary` in a terminal or a script.

## Steps

Stop any script that runs them. Open the review on the window's Reviews screen:

- Keep or drop a finding, and comment, on its card in the diff.
- Write the overall comment, or ask for one, in the bar under the diff, then pick Comment, Approve, Request changes or Dismiss.

`review ask`, `answer`, `dismiss` and `show` stay. An agent still stores the overall comment with `review summary --body` when you ask for one.

## Check

`overbridge review post` is refused and names the Reviews screen.

## Go back

Install the previous release and pin it, then run `overbridge server restart`.
