+++
title = "Cron schedules start workspaces"
description = "A schedule in the root config now starts its task in a new workspace when it is due. A schedule never has two runs at once, runs missed while the server was down fire once, max-workspaces still applies and overbridge automation lists every run, skip and failure."
date = 2027-01-01

[extra]
group = "added"
docs = "docs/guides/configure.md"
media = "demos/cli-cron-schedules-0cc9be18.mp4"
+++
