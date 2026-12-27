---
name: audit-history
description: 'Recommend cuts from recorded history: review noise and how to prevent recurring findings, time and context usage, slow checks, unneeded questions to the user. Use for "audit-reviews", "optimize-usage", "perf-recommend", "audit-asks".'
disable-model-invocation: true
---

# Audit history

Read-only in every mode: it reads recorded findings and history and proposes changes. It edits and files nothing unless asked.

Pick the mode from the request, then read its file (beside this one) and follow it; read no other.

| Mode | File | The request is about |
| --- | --- | --- |
| `reviews` | `reviews.md` | review findings: noisy personas and bots, false positives, duplicated coverage, how to prevent what reviews keep finding, the Perf findings view |
| `usage` | `usage.md` | where time and context went in general: queue wait, skills, hooks, CLAUDE.md, capacity, "what should I trim", the Perf (@perf) tab |
| `perf` | `perf.md` | one repo's slow or often-repeated tools (check, lint, test, build), failed reruns, permission prompts |
| `asks` | `asks.md` | questions put to the user with `AskUserQuestion`: which were needed, and the patterns that were not |

If the request fits none or several, ask which. `usage` hands one slow repo check to `perf`.
