## Step 6: Apply the simple findings (own code only)

**On your own code** (the plan's `own`, Step 1), fix what is small and clear-cut, then report it. Pick only from the aggregate's `summary.apply`: every change-requested finding, plus a nit only when a change-requested finding sits on the same spot (same file, within 3 lines). Never apply a nit-only spot; it stays in the report.

**On someone else's code, apply nothing.** Report and stop; editing another person's branch needs their invitation. Say in one line that fixes were withheld because the branch isn't yours.

Judge each finding on **size and certainty**, not severity tier. A `change-requested` can be a one-liner and a `nit` can be a redesign:

**Apply** when the fix is mechanical or local, and there is one obvious right answer:
- Deleting a redundant wrapper, duplicated mapping, or vacuous assertion
- Extracting a shared helper or test fixture already duplicated verbatim
- Adding a test case for an uncovered branch that the existing harness already supports
- Renames, missing `readonly`/`as const`, tightening a loose type

**Leave for the user**, with a recommendation:
- Anything that changes public API, a component contract, or an exported type
- Anything touching behaviour the tests don't pin down, or needing a product/design call
- Refactors spanning several files, or that would restructure a module
- Anything with two reasonable fixes where picking one is the author's call
- Anything a persona flagged as `future` and framed as its own ticket

Then, in order:

1. **Record the outcomes now**, before anything else: `mcp__overbridge__review_outcome {"dir": "<SCRATCH>", "fixed": "<ids you fixed>", "skipped": "<ids you left>", "notes": "{\"<fixed id>\": \"<how you fixed it>\"}"}`, the ids from `findings` in `<SCRATCH>/aggregate.json` (the summary caps `top`), every finding named once. Call it even when you fixed nothing (all `--skipped`). Re-record a fix you later back out with `--skipped`; the newest outcome wins, but a finding the user decided keeps their decision, and give it a specific reason with `findings_dispose` as below. `notes` says how each fixed finding was fixed, one line per id; from the next major release every fixed id needs one. Each `--skipped` id is recorded as not-actioned, `left-unfixed`, unless it already has a not-actioned reason. An unrecorded outcome is inferred at the next aggregate on this branch for change-requested findings only (fixed where its lines changed, skipped elsewhere), which is coarser than yours; nits and future findings stay undecided. In the same step, replace that `left-unfixed` default with a specific decision for every finding you did not fix and the user did not decide, with `mcp__overbridge__findings_dispose {"items": "[{\"id\": \"<id>\",\"outcome\": \"not-actioned\",\"reason\": \"<category>\",\"note\": \"<one line why>\"}]"}` (the ids are the same; `mcp__overbridge__findings_taxonomy` lists the reasons). A finding left for the user is `needs-human`; one the panel got wrong is `incorrect-claim`, `misread-context` or `already-handled`; a naming or wording nit is `nitpick-style`, not `ignored`; `ignored` is the last resort and its note must say why.
2. **Prove each fix.** For an added test, mutate the source it targets, confirm the new test goes red, and restore. For a refactor, the existing tests must stay green.
3. Run the repo's own checks on the touched code, smallest scope that proves the change:
   ```text
   mcp__overbridge__config_get {"key": "commands.typecheck"}
   mcp__overbridge__config_get {"key": "commands.lint"}
   mcp__overbridge__config_get {"key": "commands.format"}
   mcp__overbridge__config_get {"key": "commands.test"}       # scoped to what the branch changed; CI runs the full suite
   ```
   Run `format` with `overbridge fmt <repo>` and discard what it changed in files the branch does not touch and that had no uncommitted edits before it ran. Run the others through the check queue: `overbridge check <repo> -- <command>` (it runs in the repo's dev shell). An unset key means the repo has no such command: say so rather than guessing one. Follow the repo's `CLAUDE.md`/`AGENTS.md` for how to scope a run.
4. **Re-review your own fixes: narrowly.** The panel never read your fixes, and a fix is where a fresh defect lands (a moved symbol, a weakened assertion, a rename that missed a caller). This round runs at the session's deepest context, so scope it to where a fix can go wrong.

   **Skip the round when every applied fix was a nit** (a redundant comment removed, a `readonly` added, a rename). A fix that needed judgement was not a nit. Say in the report that the round was skipped and why.

   Otherwise spawn it over **the fixes alone**, never the whole branch diff, from their own scratch patch. This runs before step 5, so the fixes are normally still uncommitted:

   ```sh
   SCRATCH="${TMPDIR:-/tmp}/mob-fix-$(git rev-parse --short HEAD)-$(date +%s)"
   mkdir -p "$SCRATCH"
   git diff HEAD > "$SCRATCH/diff.patch"                                  # uncommitted fixes
   [ -s "$SCRATCH/diff.patch" ] || git show HEAD > "$SCRATCH/diff.patch"  # already committed
   ```

   Give each persona the Step 3 contract (`spawn.md`) plus what was already verified, so it doesn't re-report settled ground. Spawn only:
   - **Personas whose own findings you applied.** Not one that reported nothing or whose findings you left for the user.
   - **Any persona whose lane covers a test file you added** (its guard ran against the original diff, so nothing else reviews a test you introduce).
   - **Any persona whose guard your fixes newly satisfy** (a fix that touches markup when the diff had none brings in `persona-ui`).
   - **`code-review` at `low`, only when you applied one of its `change-requested` findings**: a bug fix is the likeliest place for a new bug. Point it at the fix scratch patch, not the branch.

   A persona whose lane a fix only passed through, without asking for it, is **not** in this round.

   **One round, hard cap.** Drop its findings Copilot already raised (Step 4's filter), apply the same size-and-certainty judgement to the rest, then report whatever remains rather than spawning a third round.
5. Commit as one commit in the repo's commit convention (Conventional Commits by default, e.g. `refactor(<scope>): act on mob-review findings`, or `fix(...)` if behaviour changed), body listing what changed and why. When `mcp__overbridge__ship_prepare` prints `commitSubject` or `attribution`, the `ship-pr` skill's "Commit style" wins over this. Then call `mcp__overbridge__review_mark {}`, so a repeat panel run on this tree reports `alreadyReviewed` and stops, and each fixed finding records this commit. Push if the branch already has a PR, unless the caller said not to (`ship-pr` pushes after its own checks).
6. In the final summary, give every finding its own line, nits included, never a count: its id, its summary and `applied` (how) / `left for you` or `dismissed` (why).

