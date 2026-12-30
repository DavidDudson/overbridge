---
name: propose-changes
description: 'Approval gate for the kinds of change agent.approvals marks (code comments by default; agent files, READMEs and docs when on): submit diffs for the user to approve. Comments mode serves "comment-recommend". Use before changing one of those kinds.'
---

# Propose changes

Some changes are the user's to approve, not yours to apply. You propose them; the user reviews each one; you commit only what they accepted.

Inside a workspace, `agent.approvals` in the root `config.yml` decides which kinds need approval; `mcp__overbridge__ship_prepare` prints them as `approvals`. By default only code comments do. Edit a kind that needs none directly: `propose_add` refuses it. Outside a workspace every change needs approval.

## What goes through it

| `approvals` key | Covers |
| --------------- | ------ |
| `agent-files` | `CLAUDE.md`, `AGENTS.md`, `plugin/skills/**/*.md`, `.claude/`, `.cursorrules`, `.github/copilot-instructions.md` |
| `readmes` | `README`, `CHANGELOG` |
| `docs` | `docs/`, doc-site pages, any other `.md`, `.mdx`, `.rst` or `.adoc` file |
| `comments` | a diff whose every added and removed line is a comment |

| Also | |
| ---- | --- |
| code | anything else inside a workspace: **not** a proposal. `propose_add` refuses it; make the edit directly |
| other | anything else **outside** a workspace (a dotfile, another repo, a plain folder): a proposal, since the user approves each change |

A diff that mixes a comment into a code change is code. Keep the comment out of that edit and propose it on its own.

## 1. Submit

- A change you have not made yet: write it as a unified diff of **one file** in the current repo or folder. Pass `dir` for another one, such as a dotfiles repo. Read the file as it is now first, so the context lines match. Then call `propose_add` with `diff` and `why` (what the user gains; they read it beside the diff). A diff you wrote to a file in your scratch folder goes in `patch`. Do not edit the file: nothing is applied until the user approves.
- A change already in the working tree (a doc edit made earlier in the session): send `git diff -- <file>` with `applied: true`. Approving keeps it, denying reverts it.
- Comments (the last step before shipping, when `approvals.comments` is `true`): read `comments.md` (beside this file) and follow it. It gates on that, picks the few comments worth adding, and writes the proposals file. It calls `propose_add_comments` with it, then comes back to steps 2 and 3 here; it leaves the commit to the caller.

One proposal per file and topic; several small ones review faster than one large one. A refusal names the reason (code, a diff that does not apply): fix that and submit again.

## 2. Review

Call `propose_review` without asking first: the review is where the user decides. It opens the review in the workspace's diff pane, in place of the diff, and waits. The user sees one proposal at a time, with its place ("2 of 5") and your reason:

| Key | Does |
| --- | ---- |
| `y` | approve: the change is applied |
| `n` | deny: dropped (an `applied` change is reverted) |
| `c` | change: the user types what they want different and it comes back to you |
| `e` | edit: their editor opens on the file at the change, and what they save is the accepted version |

The call returns when every proposal is decided, or the moment the user asks for a change. It returns `{done, approved, denied, changed, notes, edited, pending, commit, summary}`. `closed: true` means they closed the pane with proposals still open; `timedOut: true` means the wait ran out. In both, ask the user how to go on, or call `propose_review` again to carry on. While any proposal is open, the workspace's sidebar card shows "waiting" with the count. The user opens the review from Proposals in the window (Alt-P).

## 3. Revise

Each `changed` entry is `{id, file, note}`: the user's words. Rework that proposal to do what the note says, and read the file again. Send it with `propose_update` (`id`, `diff`, and `why` if the reason moved). The user sees the revised proposal again. Then call `propose_review` again. Repeat until `done` is true. Never resubmit a denied proposal.

`notes` (left out when empty) holds `{id, file, note}` for approved and denied proposals: the user's words on single lines, numbered as in that proposal's diff. Act on them after step 4 has committed and cleared this batch: send what they ask as a new proposal with `propose_add`, or make it directly when its kind needs no approval. Never resubmit a denied proposal.

## 4. Commit

When `done` is true, `commit` lists `{dir, files}` per repo. Stage exactly those files, commit them (`docs: ...`, or the repo's convention), then call `propose_clear`. When `mcp__overbridge__ship_prepare` prints `commitSubject` or `attribution`, `../ship-pr/SKILL.md` "Commit style" wins. An edited file is committed as the user left it: do not touch it. Denied proposals leave nothing to commit.

When an open proposal no longer applies (the change was made another way, or is no longer wanted), remove it with `propose_withdraw` (`id`). Never withdraw one to skip the user's decision and then make the change yourself.

## Report

One line: how many proposals were approved, denied, edited and changed, and the commit.

## Rules

- Never apply a change of a kind that needs approval yourself: propose it.
- Never edit a file a proposal covers while it is open, and never commit one the user did not accept.
- Never push. Committing is the caller's step.
