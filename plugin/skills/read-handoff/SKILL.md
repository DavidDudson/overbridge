---
name: read-handoff
description: Fetch the latest handoff file for this overbridge workspace, check the checkouts still match it, and continue from its Next line. Pairs with /clear, so a long session can restart cheaply. Use when the user says "read-handoff", "read the handoff", "pick up from the handoff", "continue from where we left off", "resume the last session", or runs /clear then asks to carry on. Pass `--list` to see recent handoffs. Also use to write one when the user asks for a handoff.
---

# Read Handoff

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

A handoff is a markdown file the previous session wrote before it was cleared: what is done, what is half done, and what comes next. This skill finds the newest one, checks it against the checkouts, and continues. The format, and who writes handoffs, is in `HANDOFF-FORMAT.md` beside this file; read it too when the user asks you to write a handoff.

## Extensions

Extension files can add to this skill without changing it. Run `overbridge skill begin read-handoff --phase write,resume` once, first, whether reading or writing a handoff (it also checks prereqs and returns the workspace, claims and config). `ext.<phase>` in its JSON is that phase's text, left out when empty: follow it at the step marked `ext: <phase>` as well as this skill. If `ok` is false, say `error` in one line and carry on without extension text. This departs from the other skills, which stop: `read-handoff` is what `thaw`, `relaunch` and an unblocked workspace start every agent on, often with nobody watching, so it must not stall on a missing prerequisite. Where the two conflict, the extension wins. Its phases: `write` (handoffs an agent writes: sections and rules added to `HANDOFF-FORMAT.md`; not the ones `icebox` and `relaunch` write) and `resume` (reading one: checks or steps once the drift check in Step 3 passes). A section a `write` extension adds may be missing from a handoff (one written before the extension, or by `icebox` or `relaunch`), so treat such sections as optional.

## Step 1: Find the handoff directory

Accept an optional argument: `--list`, or `--then <request>`. `overbridge thaw --prompt` passes `--then` when someone asked the thawed workspace for something. Check for `--then` first: everything after it is the request, word for word, even when it contains `--list`.

The directory is `$OVERBRIDGE_ROOT/<workspace>/.overbridge/handoffs/`. The workspace is the `workspace` that `skill begin` returned (the same as `overbridge whoami`: it follows `$OVERBRIDGE_NAME`, then cwd). It sits beside the repo worktrees, outside every repo, so nothing in it can be committed.

Handoffs are per workspace. The guard blocks other workspaces, so never read or act on another workspace's handoff.

## Step 2: Pick the newest file

```sh
ls -t <handoff dir>/*.md
```

Take the first. With `--list`, show the five newest instead (name, modified time, `Next:` line, and whether a `.picked-up` marker sits beside it), then stop.

If there is none, say so and stop. Don't rebuild the context from git history unprompted. Offer `resolve-feedback` (pickup) or `overbridge status` instead.

If the newest file is more than a working day old, or already has a `.picked-up` marker, say so and ask before continuing from it.

With `--then`, never stop or ask here: the request is the newer instruction and nobody may be watching. An old or picked-up handoff is mentioned and read anyway. With no handoff, say so and go straight to the request.

## Step 3: Read it and check for drift

Read the whole file. Then check its `## State` table against `overbridge status` and each repo:

```sh
git -C <repo> rev-parse --abbrev-ref HEAD
git -C <repo> rev-parse --short HEAD
git -C <repo> status -s
git -C <repo> merge-base --is-ancestor <recorded SHA> HEAD && echo descendant
```

- **Matches** → carry on.
- **Moved forward** (the ancestry check prints `descendant`, because someone pushed or merged the default branch) → mention it and carry on.
- **Different branch, missing commit, a claim the workspace no longer holds, or uncommitted changes the handoff doesn't list** → stop and show the user the difference. Don't continue on a checkout the handoff doesn't describe. To get back on a branch, use `overbridge checkout <repo> <branch>`; never `git switch`.

`ext: resume`: once the checkout matches or has moved forward, follow `ext.resume` from `skill begin` if present, such as a check to run first or how to treat a section a `write` extension added. If it stops you, stop here: Step 4 has not marked the handoff picked up, so the next session can read it again.

## Step 4: Mark it picked up

```sh
touch <handoff>.md.picked-up
```

This stops `--list` from offering the same handoff as unread.

## Step 5: Summarise and continue

Give the user a short summary: item, branch, what is done, and the `Next:` line.

With `--then <request>`, carry out the request (a slash command such as `/resolve-feedback #123` is a skill to invoke) in place of the `Next:` action, and say that the `Next:` line was set aside.

Without `--then`, do the `Next:` action:

- A skill (`mob-review`, `ship-pr`, `resolve-feedback`, …) → invoke it.
- A command or a numbered next step → do it.
- A question for the user, or anything that needs a decision the handoff left open → ask it, then continue.

Before you Read a path from `## Key files`, confirm it exists: Glob it, or `git -C <repo> ls-files '*<name>'`. A path with no repo folder is relative to the repo the session started in, so try each repo in `## State`. One that is gone was renamed or deleted since the handoff: search once by file name (`git -C <repo> log --oneline -3 --diff-filter=DR -- <path>`), then carry on without it rather than trying variants.

Treat **Decisions** as settled. Don't reopen them unless the checkout or the user contradicts them. Treat **Gotchas and dead ends** as already tried.

## Rules

- Read the handoff in full before acting. The `Next:` line alone misses the in-progress notes.
- Never act on another workspace's handoff.
- Never delete handoff files. They are the trail across sessions.
