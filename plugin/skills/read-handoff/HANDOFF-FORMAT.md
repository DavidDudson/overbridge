# Handoff format

One file per handoff, written by one session and read by `read-handoff` in the next one.

**Extensions** (`ext: write`): use `ext.write` from `skill begin` if present. It comes from the one `mcp__overbridge__skill_begin {"skill": "read-handoff", "phase": "write,resume"}` call that `read-handoff` makes first, whether reading or writing. Make the call now if this session hasn't. If it fails, write in this format anyway. Follow it with this file, such as a team's extra sections or rules for a section; where the two conflict, the extension wins. With no extension file the format below is all there is. The handoffs `overbridge icebox` and `overbridge relaunch` write themselves keep their fixed sections and don't read it.

**Where:** call `mcp__overbridge__handoff_new {"reason": "context|manual"}`. It creates the file under this workspace's `.overbridge/handoffs/` with the `## State` table filled from the checkouts, and prints its path. Then fill in the title, `Next:` and the sections below.

**Who writes one:**

- A session whose context is running low, once it has finished the task in hand (reason `context`). Write it when you notice, or when the user asks.
- A session `phase` asks to (reason `context`), which it does when `work.handoff.context-pct` in the root `config.yml` is exceeded at a phase change. Write it at once, then carry on: do not stop, and skip the `/clear` message below.
- Anyone, when the user asks for a handoff (reason `manual`).
- `overbridge icebox` writes one itself (reason `icebox`) when it pauses a workspace; `overbridge thaw` then starts the agent on `/read-handoff`.
- `overbridge relaunch` writes one itself (reason `relaunch`) before it restarts the agent with new settings, and the new agent starts on `/read-handoff`.

Write for a reader who has none of this conversation. Give facts the reader can check, such as SHAs, paths, and commands, rather than an account of how the session went. Leave out any section with nothing in it.

```markdown
# Handoff: <item id or PR title> <goal in one line>

Next: <the first action, as a skill name or command, such as `ship-pr`>
Reason: context | manual | icebox | relaunch
Workspace: <name>

## State

| Repo | Branch | HEAD | Uncommitted |
| --- | --- | --- | --- |
| app | feat/thing | abc1234 | none |

## Done

- <what is finished, with commit SHAs>

## In progress

- <half-done work, uncommitted files, and what they still need>

## Next steps

1. <ordered, concrete: the file, the command, the skill>

## Key files

- `<repo>/path/to/file.ts`: <why it matters>

Start every path with the repo folder name (as in the workspace directory) or write it absolute: the next session starts in one repo, so a bare `src/x.rs` resolves there and fails when the file is in another. Paths must exist at write time; for a file you deleted or renamed, say so.

## Decisions

- <what was chosen and why, so the next session does not reopen it>

## Gotchas and dead ends

- <what was tried and failed, and anything surprising>

## Verify

- `<command that proves the current state, such as the targeted test run>`
```

The `Next:` line is what `read-handoff` acts on, so name a skill or a command, not a vague intent.

Refer to items, issues and PRs by title with their number, never by number alone.

After writing, tell the user the path and that `/clear` then `read-handoff` continues from it.
