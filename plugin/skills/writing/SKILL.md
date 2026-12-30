---
name: writing
description: 'Write or tighten prose: tickets, spikes, design pages, PR text, code comments, agent files, UI text, marketing copy. Use for "tighten this", "de-slop", "write this up".'
---

# Writing

Say the same thing plainly, with nothing extra. A longer literal sentence beats a short packed one. Apply these while drafting, not as a second pass.

## Every text

- Text for a public repo names no employer, customer, private repo, internal host, tracker key, person or local path, also not in other words. Leave it out. This wins over a rule elsewhere that asks for a tracker key, such as `TODO(ENG-123)` or a Jira key in a PR title. Use a GitHub issue number or none.
- Lead with the conclusion or the ask.
- Don't join parts of a sentence with a colon or semicolon. Write two sentences. This covers commit bodies and review replies too. Labels, lead-ins to a list and title prefixes such as `fix:` are fine.
- Keep a sentence only if it changes what the reader knows or does. Cut background they already have, recaps, closing summaries and offers of more help.
- Give the number, name, path or error text instead of an adjective. "Export takes 11 minutes, down from 14", not "significantly faster".
- One term per thing, repeated. Name who does what.
- State the claim. No "not X but Y" against a view nobody holds, no run-up ("it's worth noting", "here's the thing"), no dramatic fragment or quotable last line.
- List as many items as there are. Don't pad to three.
- Plain verbs: "is", "has", "use", "decide". Not "serves as", "boasts", "leverage", "delve", "crucial", "robust", "seamless", "underscore".
- No trailing "-ing" clause that interprets the fact before it ("..., highlighting the need for").
- Attribute a claim to a named source or drop it. Never invent a number, quote or reason.
- Format only for lookup: a table for parallel cases, a list for steps, sentence-case headings. No decorative bold, emoji or heading over two sentences.

When editing someone's text, keep their claims, certainty, quotes and voice.

## Simplified Technical English

STE (ASD-STE100) helps a reader who must act on the text exactly. It makes an argument read like a manual and drops the "because" and "unless" that carry it.

| Text | STE |
|---|---|
| Runbooks, repro and migration steps, acceptance criteria, error messages not shown on screen, agent instructions | Apply |
| Tickets and PR descriptions | Global English, below |
| Spikes, design pages, code comments that explain why, chat, copy | Don't apply |
| UI text | UI text, below |

Applying it: write one action or fact per sentence, about 20 words at most. Use the imperative and active voice. Put the condition before the action ("If the check fails, stop"). Keep articles. Use no noun stacks over three words.

Tickets and PR descriptions follow Global English (John Kohl) instead: no limit on vocabulary or length, but nothing a reader could parse two ways. Keep articles and "that". No noun stacks. Give "it", "this" and each "-ing" word an obvious referent. Put "only" next to what it limits.

## Records: tickets, spikes, design pages

Professional and impersonal: no "I", no jokes, no account of how you found it. Write for someone reading it in six months with no context. Use the repo's template where it has one.

| Ticket part | Holds |
|---|---|
| Title | The outcome or the fault, not the activity |
| Problem | What happens now, who it affects, the evidence |
| Expected | What should happen |
| Acceptance criteria | Lettered (**A.**, **B.**), each confirmable by a test, a command or a look at the app |
| Out of scope | Only what a reader would assume is included |

Propose a solution only when it is decided or asked for.

| Spike or design page part | Holds |
|---|---|
| Answer | The recommendation or finding, first |
| Question | What had to be decided, and the constraints |
| Options | One row each: cost, risk, what rules it out |
| Evidence | Measurements and links, enough to check the answer |
| Open questions | Each with who can answer it |

## PR descriptions

Follow `../ship-pr/TEMPLATE.md`. Write what changed for the reviewer. The diff covers how.

## Code comments

Default to none. Add one line only for a reason the code can't show: an external constraint, an ordering dependency, a deliberate unusual choice. State it as a standing fact: no history, "currently", ticket numbers or defence against a reviewer. The one exception is a TODO, which carries its ticket id: `TODO(1234)`, or the tracker key, as in `TODO(ENG-123)`.

## Agent files (`AGENTS.md`, `CLAUDE.md`, skills, rules)

Write a rule as a plain imperative with its trigger. Leave out what the model does unprompted and what another loaded file says. No "IMPORTANT", all-caps or motivation that changes no decision. To shorten an existing file, follow `../distill/SKILL.md`.

## UI text

Every string an app, CLI screen or mod shows: headings, labels, buttons, tooltips, empty states, errors, status. These rules, not Simplified Technical English, govern every on-screen string, errors included. The reader is a power user who knows the product, so name things and skip the teaching.

| Element | Rule | Write | Not |
|---|---|---|---|
| Heading, tab, group, column | Noun or noun phrase, 1 to 3 words. Never a question, sentence or "Your ..." | "Activity", "Failures" | "What's slow or broken" |
| Button, menu item | Verb, plus the object when the context doesn't show it. Never "OK" or "Yes" | "Delete branch" | "Yes, do it" |
| Toggle, setting | Names what is true when on | "Show drafts" | "Would you like to see drafts?" |
| Tooltip | Adds what the control can't show: effect, shortcut, unit, why disabled. Otherwise none | "Needs a clean worktree" | "Click to refresh" |
| Empty state | The fact, then an action only if one applies | "No open PRs" | "Nothing to see here yet!" |
| Error | What failed, the cause if known, what to do. Keep the raw error text | "Push rejected. The branch is behind main" | "Oops, something went wrong" |
| Progress | Verb in -ing form, then "…" | "Fetching…" | "Hang tight while we fetch" |
| Confirmation | Title names the action and target. The button repeats the verb | "Delete 3 workspaces?" / "Delete" | "Are you sure?" / "OK" |

- Sentence case. No period after a heading, label, button or one-clause message. No exclamation marks.
- No "we", "I", "please", "sorry", "just", "simply" or jokes. Use "you" only to tell the user apart from other people or agents.
- One name per thing across headings, buttons, messages and docs. The action keeps its verb in the button, progress text and result.
- Use the domain's own terms and abbreviations (PR, CI, worktree) without expanding them.
- Don't repeat what the surrounding heading, column or icon already says.

## Copy

Marketing, landing pages, announcements, release notes.

- Settle the reader and the one action before writing. Ask if unknown.
- Open with what the reader gets, in their words.
- One idea per screen or paragraph, one call to action.
- Prove each claim with a number, example or named customer, or drop it.
- Contractions, "you", varied sentence length and some personality are fine. Superlatives and hype ("revolutionary", "game-changing", "unlock") are not.
