+++
title = "Name Jira workspaces for the ticket title"
description = "A new {title} placeholder in project-management.workspace names a workspace for the ticket title, so you can tell workspaces apart without looking up ticket numbers. From the next major release it is the Jira default; until then set workspace: \"{title}\", or turn the default on early with OVERBRIDGE_NEXT=1. Claims and branches still use the ticket key."
date = 2027-01-01

[extra]
group = "changed"
breaking = true
docs = "migrations/jira-workspace-titles.md"
media = "demos/cli-jira-workspace-title-8b3c4576.mp4"
+++
