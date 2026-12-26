# Comments mode: recommend comments

Where comments need approval, add none while you work. The one exception is a TODO that carries a ticket id: `TODO(1234)`, or the tracker key, as in `TODO(ENG-123)`. This step is the one place a comment can still get in. Propose the few that earn their place; write only those the user approves.

## 1. Gate

Call `mcp__overbridge__ship_prepare {}`. When `approvals.comments` is not `true`, stop: say the step does not apply and change nothing. (`propose_add_comments` itself does not check this: the gate is yours.)

Run it only after the checks pass, and never on a branch whose diff is empty.

## 2. Propose

Read the branch's diff (`git diff origin/<default>...HEAD`, or for a stacked layer against the branch below). Propose a comment only where the repo's `CLAUDE.md`, then the global one, says a comment belongs. That is almost always **why** the code is as it is: a non-obvious constraint, a workaround with its cause, an invariant a reader cannot see. Never propose what the code already says, a restatement of a name,
a changelog, a TODO, commented-out code, or a README or docs edit.

Write the proposals as a JSON file in your scratch folder (`$TMPDIR`), an array of one-line comments:

```json
[{ "file": "src/queue.rs", "line": 42, "text": "the lock is taken first so a stale ticket cannot start twice", "why": "a reader cannot see the ordering requirement" }]
```

The proposals file path is relative to the repo directory or absolute. In it, `file` is relative to the repo directory and `line` is the 1-based line of the code the comment goes above. The text has no comment marker.
Put the most useful proposals first: `propose_add_comments` keeps three per file and drops the rest.

## 3. Submit them for review

Call `propose_add_comments` with the file. It caps the proposals at three per file. It turns each into a proposal: the one-hunk diff that inserts the comment above its line, indented like it. It returns the `ids` and how many it `dropped`. With none left, say so and stop.

## 4. Review

Run the review from `SKILL.md` (steps 2 and 3): `propose_review`, then `propose_update` for each change the user asks for, until `done`. The user approves, denies, changes or edits each comment in the diff pane; there is no separate table or question.

## 5. Leave the edit uncommitted

Approving writes exactly the comment above its line and nothing else. Leave it uncommitted. The caller commits `commit`'s files after the review panel, so the panel reviews the diff without the comments. It makes them their own commit (`docs(comments): ...`, or `chore(comments)` if the repo's convention has no `docs`). Once they are committed, call `propose_clear`. Then run the narrowest check that covers the touched files through `overbridge check`. A comment can still break a file (a `//` before a line in a JSON-with-comments file, say).

## Report

One line: how many comments were proposed, dropped by the cap, approved, denied and edited, with the files.

## Rules

- Never write a comment yourself: only an approved proposal lands, and it inserts the comment above its line and changes nothing else.
- Never add a README or docs edit here.
- Never push. Committing is the caller's step.
