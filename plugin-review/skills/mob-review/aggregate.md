## Step 4: Aggregate

Collect each persona's JSON (drop any that failed to parse, and say which). Combine all `findings`. Don't re-litigate or merge across personas: lanes don't overlap by design, so a duplicate means a persona strayed; drop the out-of-lane one.

`code-review` has no lane, so it will overlap. When one of its findings names the same file/line and problem as a persona finding, keep the persona's (it carries the lane's rubric) and drop the `code-review` copy. Its cleanup nits squarely in `persona-code-quality`'s lane go the same way when that persona ran, and so does a `code-review` finding that an in-lane persona's SKILL.md lists as an explicit exception, even when that persona reported nothing.

Persona pairs that can land on the same line:

- **`persona-production-protector` (irreversible/one-way change) vs a `persona-database` drop/rename sequencing finding** → keep `persona-database`'s mechanics finding and fold production-protector's rollback verdict into its `detail`.
- **`persona-test-design` versus a behaviour-persona finding** (`persona-error-handling`, `persona-async-state`, `persona-resilience`) on the same code → keep both (one names the defect, the other the missing test) and put them next to each other in the report.

**Read `aggregate-cases.md` when** Step 1 saved a non-empty `$SCRATCH/copilot.jsonl` (the Copilot drop, which runs here, before triage), or PRs are stacked above this branch (`gh pr list --base <branch> --state open`; the stack check runs after triage and before ranking). Otherwise skip it.

**Triage for merge, not polish.** The panel protects production and gets the change merged; it doesn't polish. Apply these after the Copilot drop, using the Step 1 ownership check:

- **Performance (any code).** Keep a finding only when the cost is major: it grows with data size or session length until a user can see it (a freeze, a leak, a full-list scan per row, a request per row), or it adds a heavy dependency to a first load. Drop minor and speculative ones ("could memoise", "allocates a new array"). Premature optimisation is not a finding.
- **Someone else's code.** Drop most nits. A nit stays only when it describes behaviour a user or production would notice; style, naming, comments, type tidy-ups, `readonly`, simplifications and missing tests don't make the cut. Downgrade a `change-requested` to `nit` when no concrete production failure sits behind it (a standards deviation, a test-structure complaint, a missing test case), then apply the nit rule.
- **Own code.** Keep nits: Step 6 fixes the small ones for free, and the author asked for the full read. Still downgrade a `change-requested` with no concrete production failure to `nit`.

Count what triage dropped or downgraded per persona for the Step 5 table.

Rank: **change-requested → nit → future**, then group by persona within each tier.

