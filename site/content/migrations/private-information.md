+++
title = "Keep private information out of public repos"
description = "On the next major, the guard and overbridge's own writes refuse private names, hosts and paths in anything sent to a public GitHub repo."
weight = 3

[extra]
release = "next major"
+++

## Who is affected

Your agents, skills or extensions write to a public GitHub repo, or push to one, with text that names a private repo, a Jira host or key, your user name, a local path or a term you list. A repo that cannot be read counts as public. Binary files are refused too.

## Steps

1. List your organisation's words under `private.terms` and `private.patterns` in the root `config.yml`.
2. Reword the refused text.
3. When a finding is fine to publish, add the word or the finding id to `private.allow`.

## Check

Start a workspace with `OVERBRIDGE_NEXT=1` and ask the agent to comment on a public issue with one of your terms. The comment is refused.

## Go back

Unset `OVERBRIDGE_NEXT`, or move from a nightly build back to a stable release.
