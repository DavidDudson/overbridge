## Step 4: Aggregate

Every persona, `code-review` and (when the plan has it) `coderabbit-cli` wrote `<SCRATCH>/<name>.json`. Merge them in one command:

```sh
overbridge review aggregate <SCRATCH> --own      # or --theirs, from the plan's `own`
```

It prints `{findings, table, notes, unparsed, dropped, copilotBodies, tally, summary}` (and saves it as `aggregate.json`). Read `summary` first: `counts`, the ranked `top` findings (each with the `id` you name later), `coverage` per reviewer, `failed` reviewers and `next`, the exact steps. It has already:

- listed output that is not valid JSON in `unparsed`: say which persona it was, and rerun it once if it matters;
- dropped a `coderabbit-cli` finding within 3 lines of a surviving persona or `code-review` finding of the same or higher severity (same file), counted in `dropped.coderabbit`;
- dropped a `code-review` finding within 3 lines of a surviving persona finding of the same or higher severity on the same file, and any finding within 3 lines of an inline Copilot comment on the same file (`notes` says how many, per persona);
- dropped style nits (readability, structure, tests) on someone else's code;
- merged findings from different reviewers on the same file, within 8 lines and with summaries that share most of their words, into one finding whose `reviewers` names every reviewer that raised it (the others are counted as duplicates; `notes` lists the merges);
- ranked what is left: change-requested, then nit, then future, grouped by persona in panel order;
- kept nits out of `summary.top`: `summary.nits` holds one line per reviewer (count and ids), and `summary.apply` lists what Step 6 may apply (every change-requested finding, and a nit only on the same spot as one);
- inferred, when the previous panel on this branch has findings with no recorded outcome, `fixed` for those whose lines changed since and `skipped` for the rest.

What it cannot judge stays here, applied to `findings` in this order:

- **A reviewer that did not run.** A `coverage` row for `coderabbit-cli` (or any reviewer) marked `skipped`, `timed out` or `failed` is not a clean review: carry its reason into the Step 5 report and do not count it as coverage.
- **Out-of-lane duplicates.** Lanes don't overlap by design, so a duplicate means a persona strayed: drop the out-of-lane one. A `code-review` finding that names the same problem as a persona's elsewhere in the file, or one squarely in `persona-structure`'s lane (when that persona ran) or listed as an explicit exception in an in-lane persona's SKILL.md, goes the same way.
- **Pairs that can land on the same line.** `persona-production-protector` (irreversible change) vs `persona-database` drop/rename sequencing: keep database's mechanics finding and fold the rollback verdict into its `detail`. `persona-tests` versus a behaviour persona (`persona-failure-paths`, `persona-ui-input`) on the same code: keep both, side by side.

**Read `aggregate-cases.md` when** `copilotBodies` is above 0 (Copilot review bodies carry no line, so the command could not match them), or PRs are stacked above this branch (`gh pr list --base <branch> --state open`; the stack check runs after triage).

**Triage for merge, not polish.** The panel protects production and gets the change merged; it doesn't polish. Apply these with the plan's `own`:

- **Performance (any code).** Keep a finding only when the cost is major: it grows with data size or session length until a user can see it (a freeze, a leak, a full-list scan per row, a request per row), or it adds a heavy dependency to a first load. Drop minor and speculative ones ("could memoise", "allocates a new array"). Premature optimisation is not a finding.
- **Someone else's code.** A nit stays only when it describes behaviour a user or production would notice (the command already dropped the style personas' nits; drop the rest that are style, `readonly`, simplifications or missing tests). Downgrade a `change-requested` to `nit` when no concrete production failure sits behind it (a standards deviation, a test-structure complaint, a missing test case), then apply the nit rule.
- **Own code.** Keep nits in the report's nit lines: the author asked for the full read, but Step 6 applies a nit only where a change request sits on the same spot. Still downgrade a `change-requested` with no concrete production failure to `nit`.

After triage, re-sort what is left: change-requested, then nit, then future, keeping panel order inside each tier (a downgrade moves a finding down a tier).

Count what triage dropped or downgraded per persona for the Step 5 table.
