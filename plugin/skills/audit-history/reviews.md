# Reviews mode: audit review noise

Read-only: read recorded findings, propose changes. Edit and file nothing unless asked.

## 1. Gather

Use a window long enough to be typical (30 days), and say which one you used.

```text
mcp__overbridge__findings_stats {"days": "30"}             # per party (persona, other bot or source), reviewer and party/category: found, actioned, noise, reasons, overlap; the party matrixmcp__overbridge__findings_ls {"days": "30", "full": true}  # every finding with its full text, state and decision note
mcp__overbridge__findings_taxonomy {}                      # what each reason means and which count as noise
```

Source row keys are not `--source` values: `findings ls --source` takes the stored source (`panel`, `other-bot`, ...).

No findings: say so and stop. Panels record theirs at `review aggregate`, bot and human threads at `findings ingest` (pickup runs it), and decisions at `findings dispose`. The user's own comments (window `send` and `thaw`, `review send`, a submitted review) are stored as `human` findings too, and their keep or drop of a held finding is a decision `by` `user`; one of theirs left open on a PR no agent works on is not a missed capture.

Reading the numbers:

- **actioned** and **noise** are shares of *decided* findings (actioned plus not-actioned, `needs-human` included). **left** counts the `needs-human` ones: decided and not fixed. Duplicates the aggregate dropped count as overlap and are in neither share. **open** has no decision yet: a high open share means capture is being skipped: fix that before judging a reviewer.
- **noise** counts every not-actioned reason except `deferred-followup`, `needs-human` and `left-unfixed`.
- **overlap** is the share of a row's findings that another persona, bot or tool (another reviewer, on the reviewer rows) also raised, or that the aggregate dropped as a duplicate; **unique** is the rest. **uniqueActioned** (in the JSON) is what only that reviewer gave and someone acted on.
- **ignored** is the last-resort reason. A reviewer or a workspace with many `ignored` means the taxonomy is not being used: say so, and read those notes.
- **left-unfixed** is the default `review outcome` records for a skipped finding. It counts as decided, so many of them mean specific reasons are being skipped: fix that before judging a reviewer's noise share.

## 2. Find the noise

| Signal | Where it shows | What it means |
| --- | --- | --- |
| Noise share above ~50% with 10+ decided | a reviewer or source row (never `human`, which is not trimmed or retuned) | Costs more than it gives: trim or retune. |
| One reason dominates a reviewer | `byReason` | The fix is that reason's: `incorrect-claim`/`stale-knowledge` → pin its knowledge or drop its rule; `misread-context` → give it more context or narrow its lane; `repo-convention` → put the convention where the reviewer reads it (the persona, CLAUDE.md, the bot's config); `out-of-scope` → tighten its scope to the diff; `nitpick-style`/`subjective-preference` → drop the nit tier or the guard; `tooling-false-positive` → turn the tool off in the bot's config; `outdated` → it reviews a stale head. |
| High overlap, one source adds nothing unique | matrix, `uniqueActioned` = 0 | Duplicated coverage: keep the cheaper source, trim the other. |
| Same finding text across several PRs, always not-actioned | `findings ls --full`: group by summary | Repeated false positive: name it and the rule that fixes it. |
| Many duplicates the aggregate dropped | `duplicates` in the JSON | The panel and Copilot cover the same ground; the dedupe is hiding the cost. |
| Findings with no decision | `open` | Not noise, a missed capture. |

Before recommending a retune, read the full text of a sample: the ten most repeated or oldest not-actioned findings. Only the text says why a reviewer is noisy.

## 3. Report

A table ranked by findings wasted (not-actioned noise count), then recommendations:

```
| Reviewer | Found | Actioned | Noise | Unique | Top reason | Recommendation |
|---|---|---|---|---|---|---|
| readability | 42 | 21% | 71% | 90% | nitpick-style 22 | Drop its nit tier on own code |
| copilot | 30 | 40% | 50% | 20% | duplicate 9 | Keep: its unique actioned findings are real; ask for no re-review after a push |
```

Give each recommendation its evidence (counts, two or three quoted finding summaries) and the one change that fixes it:

1. **Trim**: a persona or bot to drop, its guard to narrow, or a tier to remove. Name the `persona-*` file or the `review.exclude` / `review.personas` key.
2. **Retune**: a persona rule or a reviewer instruction to change, quoting the line, for the repeated false positives.
3. **Guard and rule changes**: a convention to state where the reviewers read it, an aggregate filter (`STYLE_PERSONAS`, the Copilot window) or a bot setting.
4. **Duplicated coverage**: which of two sources to keep and why (cost, speed, uniqueness).

Say what the data cannot support: a reviewer under 10 decided findings, a window with mostly open findings, one repo dominating. Trim or retune no reviewer on fewer than 10 decided findings; collect more. Section 4 has its own threshold.

## 4. Prevent

The sections above ask which findings were wasted. This one asks how the real ones could have stopped before review. Run it when the request is about prevention, and offer it in one line otherwise.

Take every `actioned` and `deferred-followup` finding in the window, from all sources: the panel (`code-review` and the personas), CodeRabbit, Copilot and human reviewers. The list is large, so filter the file the tool saves with `jq` instead of printing it.

1. **Cluster by mistake, not by reviewer.** Group on what the author got wrong ("a doc comment detached by an inserted item", "a failed read treated as empty"). Cluster within one `repo`, and mark coverage unchecked for a repo not checked out here. Start from `category` and the folder of `file`, then read summaries and recommendations: a bot's category is empty or only a badge, and one category holds unrelated mistakes. Count a finding once when two reviewers raised it.
2. **Keep a cluster** with 3 or more findings from 2 or more PRs or workspaces (`ws`; ingested findings have no `branch`). Rank by total, then change-requested count: an `unrated` severity is unknown, not low. List a single severe one (data loss, security) apart.
3. **Check what already covers it** in CLAUDE.md/AGENTS.md, rule files, lint config, CI and the existing tests. A written rule that keeps being broken needs a stronger rung, or a `paths` scope that loads it where the mistake happens, not a second copy.
4. **Pick the highest rung that fits**, for one change per cluster:

| Rung | Prevention |
| --- | --- |
| 1 | Make it impossible: a type, a shared helper every caller goes through, generated code |
| 2 | Fail a check: a compiler or lint setting, a repo guard test, a CI script, a test harness case |
| 3 | Tell the author before writing: a scoped rule file or one CLAUDE.md line |
| 4 | Ask earlier: a step in the `plan` or `loop-item` skill, such as listing failure paths before coding |
| 5 | Leave it to review: judgement a rule cannot state. Say so |

```
| Mistake | Findings (change-requested) | Found by | Covered today | Prevention (rung) | Where |
|---|---|---|---|---|---|
| Failed read treated as empty | 14 (11) | code-review 10, coderabbit 4 | rule file, not loaded for this crate | `must_use` result type (1) | crates/x/src/read.rs |
```

Quote two findings per cluster and name the exact rule line, lint or test. Say what each costs: rungs 3 and 4 add context to every matching session. A short window or one busy repo can make a one-off look like a pattern, so say which clusters come from a single epic or stack. Give each proposal its count and window, so a later run can show whether the cluster shrank.

Apply nothing without the user's approval. A persona edit goes through the `update-personas` skill.
