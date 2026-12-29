# Revisit mode (`whip --revisit`)

A branch that sits ahead of main for days may have been overtaken: main gained the same change, or the design
moved. This mode (the old `revisit` skill) asks each such workspace's own Claude to judge, because it holds the context. The
orchestrator reads, picks and messages. It changes nothing itself.

Where it runs and `--dry-run` are as in `SKILL.md`. The orchestrator guard blocks shell loops, command substitution and file redirects: run one command per step, and never try to work around it.

## 1. Inventory

```text
mcp__overbridge__ahead {}  # live workspaces whose HEAD holds commits origin/<default> lacks
```

Each row has `ws`, `repo`, `branch`, `session`, `ahead`, `behind`, `subjects`, `lastCommit`, `pr` and `dirty`. `session` is the Claude session name, equal to the workspace name. `behind` is how far main has moved. `subjects` are newest first. `pr` is present when recorded.
Iceboxed workspaces, detached HEADs and branches with nothing ahead are not in it.

Then `ListAgents`. Match each row's `session` to a row by exact name. A session started before sessions were named may carry an auto name. If none matches, skip the workspace with "no session" and say `mcp__overbridge__tab {"workspace": "<ws>"}` reopens it.

## 2. Skip what needs no assessment

One `overbridge gh prs --repo OWNER/REPO --search "sort:updated-desc" --state merged --limit 100 --json` per repo
(`mcp__overbridge__repo_ls` gives the URL). Skip a row when:

| condition | reason |
| --- | --- |
| its branch is in the merged list | merged, the sweep removes it |
| no matching session | no session |
| `behind` is 0 and the branch has an open PR | up to date with main, still in review |

Everything else is asked: a branch with no PR, or one that main has moved past (`behind > 0`).

## 3. Ask

With `--dry-run`, go to step 4. Otherwise one `SendMessage` per workspace, to its `session`, with
`notify_when_idle: true`. A `busy` session queues the message until its turn ends.
```
Revisit <branch> in <ws>. It is <ahead> commit(s) ahead of <default> and <behind> behind.
Commits: <subjects, one per line>

Assess whether these commits are still relevant to <default> as it is now: has main gained the same change,
replaced the approach, or made the item moot? Answer in two lines, `relevant` or `obsolete`, then why.
If relevant, continue the work from where you are (merge or rebase on <default> per the repo's practice, finish
what the handoff or your plan left, ship it). If obsolete, change nothing and say what makes it so.
Don't delete the branch, close the PR or release the workspace: the user decides that.
```

Never tell a session to close, merge, force-push or delete anything: the workspace's own guard denies those
and the session stalls on the refusal.

## 4. Report

One table, in `mcp__overbridge__ahead` order:

```
| ws | branch | ahead/behind | pr | action | reason |
| --- | --- | --- | --- | --- | --- |
| m4-conditions | feat/m4 | 3/12 | – | asked | main moved past it |
| ws5 | feat/x | 1/0 | #41 | skipped | up to date, in review |
| ws7 | fix/y | 2/4 | – | skipped | no session (overbridge tab ws7) |
```

`action` is `asked`, `skipped` or `dry-run`. When sessions report back (the `notify_when_idle` reply), add a
line each: `relevant, continuing` or `obsolete: <their reason>`. List the obsolete ones last and offer to
remove them with the `cleanup` skill. Never remove one yourself.

## Rules

- Read-only: no `overbridge rm`, `release`, `checkout`, a PR close or git write.
- One `overbridge gh prs` per repo. Don't message a session twice in one run, and never the orchestrator itself.
- Don't ask a workspace that is merged or has nothing ahead: a session told to assess nothing spends its
  context deciding that.
