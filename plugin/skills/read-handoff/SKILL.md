---
name: read-handoff
description: 'Fetch the latest handoff, check the checkouts and continue from its Next line; also writes one. Use for "read-handoff", "continue where we left off".'
---

# Read Handoff

A handoff is a markdown file the previous session wrote before it was cleared: what is done, what is half done, and what comes next. This skill finds the newest one, checks it against the checkouts, and continues. The format, and who writes handoffs, is in `HANDOFF-FORMAT.md` beside this file; read it too when the user asks you to write a handoff.

## Extensions

Extension files can add to this skill without changing it. Call `mcp__overbridge__skill_begin {"skill": "read-handoff", "phase": "write,resume"}` once, first, whether reading or writing a handoff. It also checks prereqs and returns the workspace, claims and config. `ext.<phase>` in its JSON is that phase's text, left out when empty: follow it at the step marked `ext: <phase>` as well as this skill. If `ok` is false, say `error` in one line and carry on without extension text. This departs from the other skills, which stop. `thaw`, `relaunch` and an unblocked workspace start every agent on `read-handoff`, often with nobody watching. So it must not stall on a missing prerequisite. Where the two conflict, the extension wins. Its phases:
- `write`: handoffs an agent writes; it adds sections and rules to `HANDOFF-FORMAT.md`. It does not cover the ones `icebox` and `relaunch` write.
- `resume`: reading one; checks or steps once the drift check in Step 3 passes.

A section a `write` extension adds may be missing from a handoff, so treat such sections as optional. Such a handoff was written before the extension, or by `icebox` or `relaunch`.

## Step 1: Ask for the newest handoff

Accept an optional argument: `--list`, or `--then <request>`. `overbridge thaw --prompt` passes `--then` when someone asked the thawed workspace for something. Check for `--then` first: everything after it is the request, word for word, even when it contains `--list`.

```text
mcp__overbridge__handoff_latest {}
```

It reads only this workspace's handoffs and returns `handoff` (`path`, `old`, `pickedUp`, `next`), an overall `verdict`, and each repo's `verdict` with `why`. Never read or act on another workspace's handoff.

## Step 2: Decide whether to use it

With `--list`, call `mcp__overbridge__handoff_latest {"list": true}`, show the five entries, then stop.

If `handoff` is null, say so and stop. Don't rebuild the context from git history unprompted. Offer `pickup` or `mcp__overbridge__status` instead.

If it is `old` or `pickedUp`, say so and ask before continuing from it.

With `--then`, never stop or ask here: the request is the newer instruction and nobody may be watching. An old or picked-up handoff is mentioned and read anyway. With no handoff, say so and go straight to the request.

## Step 3: Read it and check for drift

Read the whole file, then act on `verdict`:

- `match` → carry on.
- `moved-forward` → mention it and carry on.
- `drift` where every `why` is `unlisted changes` or `HEAD moved forward`, and this conversation shows you made each listed edit → mention it and carry on.
- Any other `drift` → stop and show the user each repo's `why`. Don't continue on a checkout the handoff doesn't describe. To get back on a branch, use `mcp__overbridge__checkout {"repo": "<repo>", "ref": "<branch>"}`; never `git switch`.
- null → the handoff has no `## State` rows: say so and carry on with care.

`ext: resume`: once Step 3 lets you carry on, follow `ext.resume` from `skill begin` if present. It can give a check to run first, or how to treat a section a `write` extension added. If it stops you, stop here: Step 4 has not marked the handoff picked up, so the next session can read it again.

## Step 4: Mark it picked up

```text
mcp__overbridge__handoff_picked_up {"file": "<file>"}
```

This stops `--list` from offering the same handoff as unread.

## Step 5: Summarise and continue

Give the user a short summary: item, branch, what is done, and the `Next:` line.

With `--then <request>`, carry out the request in place of the `Next:` action, and say that the `Next:` line was set aside. A slash command such as `/pickup #123` is a skill to invoke.

Without `--then`, do the `Next:` action:

- A skill (`mob-review`, `ship-pr`, `pickup`, …) → invoke it.
- A command or a numbered next step → do it.
- A question for the user, or anything that needs a decision the handoff left open → ask it, then continue.

Before you Read a path from `## Key files`, confirm it exists: Glob it, or `git -C <repo> ls-files '*<name>'`. A path with no repo folder is relative to the repo the session started in, so try each repo in `## State`. One that is gone was renamed or deleted since the handoff. Search once by file name (`git -C <repo> log --oneline -3 --diff-filter=DR -- <path>`). Then carry on without it rather than trying variants.

Treat **Decisions** as settled. Don't reopen them unless the checkout or the user contradicts them. Treat **Gotchas and dead ends** as already tried.

## Rules

- Read the handoff in full before acting. The `Next:` line alone misses the in-progress notes.
- Never act on another workspace's handoff.
- Never delete handoff files. They are the trail across sessions.
