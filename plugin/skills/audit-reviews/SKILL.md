---
name: audit-reviews
description: Read the stored review findings (the mob-review panel, CodeRabbit CLI and bot, Copilot) with what was done with each, and recommend how to cut review noise: personas and bots to trim or retune, guard and rule changes, categories of repeated false positives, and coverage two sources duplicate. Use when the user says "audit-reviews", "audit the reviews", "which reviewers are noisy", "cut review noise", "is CodeRabbit worth it", "what do Copilot and the panel duplicate", or asks what the Stats findings view shows.
---

# Audit review noise

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

Read-only. It reads recorded findings and proposes changes. It edits nothing and files nothing without being asked.

## 1. Gather

Use a window long enough to be typical (30 days), and say which one you used.

```sh
overbridge findings stats --days 30 --json     # per source, reviewer and source/category: found, actioned, noise, reasons, overlap; the source matrix
overbridge findings stats --days 30            # the same as text, for the summary
overbridge findings ls --days 30 --full --json # every finding with its full text, state and decision note
overbridge findings taxonomy                   # what each reason means and which count as noise
```

No findings: say so and stop. Panels record theirs at `review aggregate`, bots' at `findings ingest` (resolve-feedback runs it), and decisions at `findings dispose`.

How to read the numbers:

- **actioned** and **noise** are shares of *decided* findings (actioned plus not-actioned except `needs-human`). **open** is the rest: a high open share means the capture step is being skipped, so fix that before judging a reviewer.
- **noise** counts every not-actioned reason except `deferred-followup` and `needs-human`.
- **overlap** is the share of a row's findings that another source (another reviewer, on the reviewer rows) also raised; **unique** is the rest. **uniqueActioned** (in the JSON) is what only that reviewer gave and someone acted on: the value it alone adds.
- **ignored** is the last-resort reason. A reviewer or a workspace with many `ignored` means the taxonomy is not being used: say so, and read those notes.

## 2. Find the noise

| Signal | Where it shows | What it means |
| --- | --- | --- |
| Noise share above ~50% with 10+ decided | a reviewer or source row | It costs more than it gives. Trim or retune it. |
| One reason dominates a reviewer | `byReason` | The fix is that reason's: `incorrect-claim`/`stale-knowledge` → pin its knowledge or drop its rule; `misread-context` → give it more context or narrow its lane; `repo-convention` → put the convention where the reviewer reads it (the persona, CLAUDE.md, the bot's config); `out-of-scope` → tighten its scope to the diff; `nitpick-style`/`subjective-preference` → drop the nit tier or the guard; `tooling-false-positive` → turn the tool off in the bot's config; `outdated` → it reviews a stale head. |
| High overlap, one source adds nothing unique | matrix, `uniqueActioned` = 0 | Duplicated coverage: keep the cheaper source, trim the other. |
| Same finding text across several PRs, always not-actioned | `findings ls --full`: group by summary | A repeated false positive. Name it and the rule that fixes it. |
| Many `duplicate` with the aggregate as decider | `by: aggregate` in the notes | The panel and Copilot cover the same ground; the dedupe is hiding the cost. |
| Findings with no decision | `open` | Not noise, a capture gap. |

Read the full text of a sample (the ten most repeated or oldest not-actioned findings) before recommending a retune: a number says a reviewer is noisy, only the text says why.

## 3. Report

One table first, ranked by findings wasted (not-actioned noise count), then the recommendations:

```
| Reviewer | Found | Actioned | Noise | Unique | Top reason | Recommendation |
|---|---|---|---|---|---|---|
| readability | 42 | 21% | 71% | 90% | nitpick-style 22 | Drop its nit tier on own code |
| copilot | 30 | 40% | 50% | 20% | duplicate 9 | Keep: its unique actioned findings are real; ask for no re-review after a push |
```

Then, each with the evidence (counts, two or three quoted finding summaries) and the one change that fixes it:

1. **Trim**: a persona or bot to drop, its guard to narrow, or a tier to remove (name the `persona-*` file or the `review.exclude` / `review.personas` key).
2. **Retune**: a persona rule or a reviewer instruction to change, quoting the line, for the repeated false positives.
3. **Guard and rule changes**: a convention to state where the reviewers read it, an aggregate filter (`STYLE_PERSONAS`, the Copilot window) or a bot setting.
4. **Duplicated coverage**: which of two sources to keep and why (cost, speed, uniqueness).

Say what the data cannot support: a reviewer under 10 decided findings, a window with mostly open findings, one repo dominating. Propose nothing to change from fewer than 10 decided findings except to collect more.

Apply nothing without the user's approval. A persona edit goes through the `update-personas` skill.
