---
name: propose-changes
description: The human approval gate for rules, docs, markdown and comment changes. Submit each as a diff with the propose tools; the user steps through them in the workspace's diff pane (y approve, n deny, c ask for a change, e edit by hand) and you get back what to commit. In zero-comments mode its comments mode (the old comment-recommend skill) lists the few comments worth adding to the branch's diff and sends them through the same review. Use when ship-pr, loop-item, update-library, resolve-feedback or merge-main calls it, when you want to change CLAUDE.md, AGENTS.md, a skill, a README or docs file, any markdown file or a code comment, or when the user says "propose changes", "propose this", "recommend comments", "which comments are worth adding" or "comment-recommend".
---

# Propose changes

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

Some changes are the user's to approve, not yours to apply: agent rules (`CLAUDE.md`, `AGENTS.md`, skills, `.claude/`), README and docs, any markdown file, and code comments. You propose them; the user reviews each one; you commit only what they accepted.

## What goes through it

| Kind | Examples |
| ---- | -------- |
| `rules` | `CLAUDE.md`, `AGENTS.md`, `plugin/skills/**/*.md`, `.claude/`, `.cursorrules`, `.github/copilot-instructions.md` |
| `docs` | `README`, `CHANGELOG`, `docs/`, `.rst`, `.adoc` |
| `markdown` | any other `.md` or `.mdx` file |
| `comments` | a diff whose every added and removed line is a comment |
| code | anything else inside a workspace: **not** a proposal. `propose_add` refuses it; make the edit directly |
| other | anything else **outside** a workspace (a dotfile, another repo, a plain folder): a proposal, since the user approves each change |

A diff that mixes a comment into a code change is code. Keep the comment out of that edit and propose it on its own.

## 1. Submit

- A change you have not made yet: write it as a unified diff of **one file** in the current repo (or folder; pass `dir` for another one, such as a dotfiles repo), read from the file as it is now (read it first, so the context lines match), and call `propose_add` with `why` (what the user gains; they read it beside the diff) and `diff`. A diff you wrote to a file in your scratch folder goes in `patch`. Do not edit the file: nothing is applied until the user approves.
- A change already in the working tree (a doc edit made earlier in the session): send `git diff -- <file>` with `applied: true`. Approving keeps it, denying reverts it.
- Comments (zero-comments mode, the last step before shipping): read `comments.md` (beside this file) and follow it: it gates on the mode, picks the few comments worth adding, writes the proposals file and calls `propose_add_comments` with it, then comes back to steps 2 to 4 here.

One proposal per file and topic; several small ones review faster than one large one. A refusal names the reason (code, a diff that does not apply, a diff that does not apply): fix that and submit again.

## 2. Review

Call `propose_review`. It opens the review in the workspace's diff pane, in place of the diff, and waits. The user sees one proposal at a time, with its place ("2 of 5") and your reason:

| Key | Does |
| --- | ---- |
| `y` | approve: the change is applied |
| `n` | deny: dropped (an `applied` change is reverted) |
| `c` | change: the user types what they want different and it comes back to you |
| `e` | edit: their editor opens on the file at the change, and what they save is the accepted version |

The call returns when every proposal is decided, or the moment the user asks for a change. It returns `{done, approved, denied, changed, edited, pending, commit, summary}`; `closed: true` means they closed the pane with proposals still open, `timedOut: true` that the wait ran out. In both, ask the user how to go on, or call `propose_review` again to carry on. While any proposal is open, the workspace's sidebar card shows "waiting" with the count, and the user opens the review with `R` on the card or `overbridge propose open` in the workspace.

## 3. Revise

Each `changed` entry is `{id, file, note}`: the user's words. Rework that proposal to do what the note says, read the file again, and send it with `propose_update` (`id`, `diff`, and `why` if the reason moved). The user sees the revised proposal again. Then call `propose_review` again. Repeat until `done` is true. Never resubmit a denied proposal.

## 4. Commit

When `done` is true, `commit` lists `{dir, files}` per repo: stage exactly those files and commit them (`docs: ...`, or the repo's convention), then call `propose_clear`. An edited file is committed as the user left it: do not touch it. Denied proposals leave nothing to commit.

## Report

One line: how many proposals were approved, denied, edited and changed, and the commit.

## Rules

- Never apply a rules, docs, markdown or comment change yourself when this skill is in play: propose it.
- Never edit a file a proposal covers while it is open, and never commit one the user did not accept.
- Never push. Committing is the caller's step.
