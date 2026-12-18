---
name: distill
description: Shorten skill and agent-instruction files without changing what they tell the agent to do. Use when the user says "distill", "tighten this skill", "cut tokens from these skills", or "this skill is too long", and names the files or skills.
---

# Distill

Make instruction files (`SKILL.md`, reference files, playbooks, `CLAUDE.md`, and `AGENTS.md`) shorter. Every rule, number, command, and name stays. Only the text that carries them gets shorter. A change in behaviour is a bug in the distill.

Take the target from the argument: file paths, skill names, or a plugin directory. With no target, ask for one.

## 1. Measure

```sh
wc -c -w -l <files>
```

Keep the numbers for the report. Note any `SKILL.md` over about 300 lines (150 to 200 is a good size). In step 2, look in it first for a mode most runs skip. Leave out copies of another project's skills that a reinstall or sync overwrites, such as a skill whose frontmatter names the repo it came from; ask when unsure. Then copy each target into a new temporary directory (`mktemp -d`) before you edit it. Step 5 compares against these copies, so changes the user made earlier are not mistaken for yours, and an untracked file can still be checked.

## 2. Find what repeats across files

Do this before touching prose, because it saves the most.

- **A block repeated across sibling files** (the same scope paragraph in every persona, the same spawn parameters in every step). State it once, in a preamble or in one reference file that each sibling names. Put it in the orchestrator's spawn prompt only when no sibling can run without that orchestrator, because a sibling run on its own would lose the rule without an error. Find candidates with `rg -c '<a distinctive phrase>' <dir>`.
- **A mode most runs skip** (a stacked-PR path, a split path, or a long template). Move it to a file beside `SKILL.md` and leave one line that says when to read it.
- **A table that copies facts another file owns.** Keep the owner's copy and point at it, unless the reader needs the facts before it can open that file.
- **A fenced block over about 20 lines that runs the same way every time** (a script, a long query). Move it to a script with a command-line interface beside `SKILL.md`, or into the repo's own CLI if it has one, and leave the one-line command.
- **Code blocks that differ in one value.** Keep one block with a placeholder and list the values.
- **Facts spread through prose** (per-environment values, per-repo settings). Collect them into one table.

Before you move a shared block, find every skill or lint that reads its wording (`rg '<a distinctive phrase>'`), and update them in the same change.

Show the user these moves and wait for a yes before making them. They change which files exist, and other skills or tools may read the old ones. The prose moves in step 3 need no approval.

## 3. Shorten the prose

| Move | Before | After |
|---|---|---|
| Turn a short process list into a sentence | A "Process" heading over two numbered steps | "Scan for the patterns below, then rewrite." |
| Flatten sub-headings | **Why**, **Pattern**, **Boundaries**, and **Tests** blocks under one rule | Flat bullets, with each test question joined to its rule |
| Cut motivation that changes no decision | "The type checker is a proof assistant." | Deleted |
| Put the fix beside the item | "Substrate" in a list, then "Substrate becomes base" later | "Substrate (base)" |
| Merge sentences that share a subject | "Read every candidate. Score each one. Compare with the judge." | "Read every candidate, score each, and compare with the judge." |
| Collect record-keeping | "Record X" at the end of each phase | One Outputs line that lists what the record holds |
| Shorten output placeholders | "[Findings that should be addressed. For each: …]" | "[Each: …]" |
| Cut the announcement | "Present the verdict in this structure:" above the structure | Deleted |

Shorten the frontmatter `description` too. It loads in every session, so it costs more per character than the body. Keep what the skill does in one clause and the phrases that trigger it. Cut the list of what is inside the skill. For a skill with `disable-model-invocation: true`, one sentence is enough.

## 3a. Terse style

Cut in this order, biggest saving first:

1. A rule the model follows unprompted, or that a file always loaded alongside this one already states (`rg -F '<phrase>' CLAUDE.md AGENTS.md plugin`). Keep one copy. Deleting a rule because another file states it is a step 2 move: show it and wait for a yes, since a sibling run on its own would lose the rule without an error.
2. A rule tied to no failure anyone saw. List it in the report with its file; delete it only on a yes.
3. Prose that is a table, checklist or `key: value`. Parallel cases get one table.
4. Emphasis: caps, bold on a rule, "IMPORTANT", "must always". Write the plain imperative and keep the trigger of a prohibition ("Don't force-push in merge mode").
5. Filler: "in order to", "make sure to", "it is important to", "note that", "you should", "as needed", "if necessary".

Keep every condition (if, unless, only when), exception, order, negation that guards a destructive act, and one-clause reason. Put the rules that matter most first: a skill keeps its first 5,000 tokens when context is compacted, and stable text before volatile text keeps the cache. A description stays under about 300 characters: what the skill does, its quoted trigger phrases, no summary of the steps.

## 4. What stays

- Numbers, thresholds, commands, flags, paths, model names, and fallbacks, exactly as written.
- Fenced code blocks. Don't edit them, except in an approved step 2 move.
- Stable ids that other files cite: rule numbers, step numbers, phase names, and heading text used as a link target. If you must renumber, fix every citation (`rg '<skill name>' <plugin dirs>`).
- A clause only one copy had. When you delete a copy because a shared file now holds the rule, move that file's extra clause to the line that remains.
- An example that is the only statement of a rule, or that shows a case the rule text cannot.
- A reason, when the agent needs it to judge a case the rule does not name. Keep it to one clause.
- Whole sentences. Keep articles and verbs. Don't replace words with arrows, symbols, or abbreviations. Compressed text makes the agent guess at the missing words.

Leave a file alone when it would lose less than about 3% of its bytes. The diff costs the reviewer more than the saving is worth.

If the text contradicts itself, names something that does not exist, or asks for the wrong thing, don't fix it silently. List it in the report. Fix it in the same change only when the right answer is not in doubt, and say that you did. This is the one case where a distill changes a name, a command, or what a step asks for.

## 5. Check nothing was lost

1. Run `diff <copy> <file>` for each file against its step 1 copy. For every deleted line, name where its instruction now lives, or why it held none. Restore any line you cannot account for.
2. Resolve every file path, skill name, step number, and heading link in the changed files, and every citation of them from other files.
3. Run the repo's own checks for skills and plugins if it has any.
4. List any `SKILL.md` still over about 300 lines in the report as a candidate for a later step 2 split.
5. Mechanical checks on each changed file: `rg -n '\b(MUST|NEVER|ALWAYS|IMPORTANT|CRITICAL)\b'`, the filler list from 3a, description length, and `rg -c` of each long line against the other skills for copies left behind.
6. Offer, and on a yes run, for a skill with branching rules (a conditional, a negation, a stop), run original and distilled on at least 3 text-only scenarios, one a trap for a conditional or negation, 2 runs each, with a no-tools subagent on a small model (`model: "haiku"`). Grade each against a written list of required and forbidden actions. The distill stands when full-success runs are not lower and rule passes stay within 5 points. Put the numbers in the report. Skip it when the saving is under 10%.

## 6. Report

Print a table with a row per file (bytes before, bytes after, change as a percentage, A/B result) and a total row. Below it, list the step 2 moves made or declined, the files left alone, and the defects found. Don't commit.
