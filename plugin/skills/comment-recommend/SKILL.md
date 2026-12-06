---
name: comment-recommend
description: Zero-comments mode's last step before shipping. List the few comments that would earn their place in this branch's diff as a capped table, ask which to keep (accept all, pick, or none) and apply only those. Runs only while the workspace is in zero-comments mode. Use when ship-pr, loop-item, update-library, resolve-feedback or merge-main calls it, or when the user says "recommend comments", "which comments are worth adding" or "comment-recommend".
---

# Recommend comments

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

In zero-comments mode the agent adds no comments while it works, so the diff a reviewer sees is free of comment noise. This step is the one
place a comment can still get in: you propose the few that earn their place, the user decides, and only the chosen ones are written.

## 1. Gate

Run `overbridge ship prepare`. When `zeroComments` is not `true`, stop: say the step does not apply and change nothing. (`comment_recommend_table` and `comment_recommend_apply` refuse as well when the mode is off.)

Run it only after the checks pass, and never on a branch whose diff is empty.

## 2. Propose

Read the branch's diff (`git diff origin/<default>...HEAD`, or for a stacked layer against the branch below). Propose a comment only where
the repo's `CLAUDE.md`, then the global one, says a comment belongs, which is almost always **why** the code is as it is: a non-obvious
constraint, a workaround with its cause, an invariant a reader cannot see. Never propose what the code already says, a restatement of a name,
a changelog, a TODO, commented-out code, or a README or docs edit.

Write the proposals as a JSON file in your scratch folder (`$TMPDIR`), an array of one-line comments:

```json
[{ "file": "src/queue.ts", "line": 42, "text": "the lock is taken first so a stale ticket cannot start twice", "why": "a reader cannot see the ordering requirement" }]
```

The proposals file path is relative to the repo directory or absolute. In it, `file` is relative to the repo directory and `line` is the 1-based line of the code the comment goes above. The text has no comment marker.
Put the most useful proposals first: the table keeps three per file and drops the rest.

## 3. Show the table

Call `comment_recommend_table` with the file. It returns `rows` (numbered), `dropped` and a `table` of file:line, comment text and reason. Show
the table. With no rows, say so and stop.

## 4. Ask

Ask once with `AskUserQuestion`: **accept all**, **pick** (the user names row numbers; ask a second question listing the rows) or **none**.

## 5. Apply

- Accept all: `comment_recommend_apply` with the same `file` and `all: true`.
- Pick: `comment_recommend_apply` with the same `file` and `pick` set to the chosen row numbers.
- None: apply nothing.

Apply writes exactly the chosen comments, each above its line and indented like it, and changes nothing else. Leave the edit uncommitted: the
caller commits it as its own commit (`docs(comments): ...`, or `chore(comments)` if the repo's convention has no `docs`) after the review
panel, so the panel reviews the diff without the comments. Then run the narrowest check that covers the touched files through
`overbridge check`, since a comment can still break a file (a `//` before a line in a JSON-with-comments file, say).

## Report

One line: how many comments were proposed, dropped by the cap, and applied, with the files.

## Rules

- Never apply a comment the user did not choose, and never edit a line beyond inserting the comment above it.
- Never add a README or docs edit here.
- Never push. Committing is the caller's step.
