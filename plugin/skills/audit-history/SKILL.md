---
name: audit-history
description: Read what overbridge recorded (the stored review findings, `overbridge history`) and recommend what to cut, in one of three modes. reviews (the old audit-reviews skill): which personas, bots and rules are noisy, repeated false positives, coverage two sources duplicate. usage (optimize-usage): where the last 7 days of time and context went, queue wait, skills, hooks and capacity. perf (perf-recommend): which slow or repeated repo tools such as check, lint and test to speed up, ranked by hours saved. Use when the user says "audit-reviews", "audit the reviews", "which reviewers are noisy", "cut review noise", "is CodeRabbit worth it", "what do Copilot and the panel duplicate", "optimize-usage", "optimise my usage", "what should I trim", "which skills are worth keeping", "which commands are slow", "why is the queue slow", "where does my context go", "perf-recommend", "where can we get time back", "what is slow", "how do I speed up my checks", "optimise the checks", or asks what the Stats findings view or the Stats (@perf) tab shows.
---

# Audit history

> Tools, not Bash: every `overbridge <command>` in this skill means the tool of the same name (`mcp__overbridge__<tool>`, listed in [tools.md](../workspace/tools.md)) with the same arguments as named fields; call the tool, never the CLI through Bash. `overbridge check` and `overbridge shell` stay Bash.

Read-only in every mode: it reads recorded findings and history and proposes changes. It edits and files nothing unless asked.

Pick the mode from the request, then read its file (beside this one) and follow it; read no other.

| Mode | File | The request is about |
| --- | --- | --- |
| `reviews` | `reviews.md` | review findings: noisy personas and bots, false positives, duplicated coverage, the Stats findings view |
| `usage` | `usage.md` | where time and context went in general: queue wait, skills, hooks, CLAUDE.md, capacity, "what should I trim", the Stats (@perf) tab |
| `perf` | `perf.md` | one repo's slow or often-repeated tools (check, lint, test, build), failed reruns, permission prompts |

If the request fits none or several, ask which. `usage` hands one slow repo check to `perf`.
