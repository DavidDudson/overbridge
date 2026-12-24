# Batch mode: several libraries, one item, one PR

A batch is allowed only when **every** bump in it is non-breaking for us:

- the from→to range stays inside one major (patch or minor; for `0.x`, inside one minor), **and**
- Phase 2 finds no breaking change marked "Affects us: Yes", and no deprecation you would apply now.

Run Phases 1 and 2 per library. Any library that fails the test above leaves the batch and gets its own run of this skill (its own item and PR). Say which and why. If one library is left, it is a normal single run.

A batch uses one item, one branch, one PR and one filled `TEMPLATE.md`. Put the batch summary table at the top and one `###` block per library underneath (see the batch note in the template). ACs are per library (`**A.** axios resolves to 1.20.0`, …) plus one shared AC for "no behaviour change".

Transitive bumps belong in batches too. When the parent's range already admits the fixed version, the fix is a lockfile refresh; then confirm the lockfile resolves `<to>`. When a parent exact-pins it, the fix is a scoped override in the manager's override mechanism. Examples are `overrides`/`resolutions` in the manifest, `[patch]` in Cargo, and a constraints file in pip. Prefer the refresh: an override is a pin someone has to remove later.
