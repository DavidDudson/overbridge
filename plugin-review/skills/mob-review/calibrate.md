## Step 7: Persona calibration (apply confident refinements)

After reporting, scan **this run** for persona-quality signals and draft fixes to the relevant persona.

**Where an edit goes:**
- A **repo-local** persona (under `review.local-dir`) → edit it in this repo.
- An **addendum** or persona from the root config's `persona-dirs` → edit it at its source (that folder, or the repo it is published from).
- A **built-in** persona → never edit the installed plugin copy, since installs are overwritten on update. The change belongs in a checkout of the overbridge repo under `plugin-review/skills/`, as a PR. Offer to open it; don't open it unasked.

- **Confident** (the evidence from this run clearly shows the persona got it wrong, and there is one obvious edit) → **draft the edit**, then list it in the summary with the persona, the evidence, and the line changed.
- **50/50** (a reasonable reviewer could side with the persona, or the fix could go more than one way) → **don't edit**. Propose the change and let the user decide.

Keep edits surgical: add an exception, tighten a guard or "Out of lane" entry, or adjust a severity. No rewrites of a persona's structure. Write the rule as it stands, with no item ids, run history or `(Observed: …)` notes; the evidence goes in this run's summary.

Signals to look for:

- **Convention conflict → false positive.** A finding contradicts a documented convention (`CLAUDE.md`, `AGENTS.md`, or a recalled memory). → Propose adding the exception to its "What you review".
- **Lane stray.** A persona reported something another lane owns (a finding you dropped in Step 4). → Propose tightening its "Out of lane" list.
- **Mis-guard.** A persona was spawned but returned `inScope:false` (guard too loose), or a clearly-relevant persona got skipped (guard too tight). → Propose a guard-column tweak.
- **Systematic noise / miss.** A persona that keeps firing the same low-value nit, or misses a pattern its lane explicitly claims. → Propose a severity or scope adjustment.

For each signal: name the persona, the observed behaviour, and the SKILL.md change, marked `applied` or `proposed (50/50)`. Back every change with evidence from this run; no speculative rewrites. If nothing surfaced, say "no persona changes." When a persona's description, guard or existence changes, update its row in this skill's panel table in the same pass.

Reviewer feedback on the eventual PR is the stronger calibration signal: if `resolve-feedback` is installed, its closing phase mines Copilot and human comments to refine the same personas. This step is the read-time counterpart.

