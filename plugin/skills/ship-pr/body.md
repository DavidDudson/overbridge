# 8. Fill the PR body

`ext: pr-body` (the PR body and title).

Use **`TEMPLATE.md` in this skill's directory** in every repo, in place of the repo's own `PULL_REQUEST_TEMPLATE.md`, unless the repo's `CLAUDE.md` says otherwise. Read it and follow its filling rules:

1. The visible items: the optional **Feature flag**, then **User-facing change**, **Functional change**, and on a performance PR **Performance** with a benchmark table that is never collapsed.
2. Screenshots, visible, with the `<!-- screenshots -->` marker until the images exist.
3. Collapsed blocks, each dropped when empty: **Acceptance criteria**, **Testing**, **Related items**, **Dependencies** (only when a manifest changed; `update-library` supplies its own filled template).

The body summarises in `**Label:** value` lines with no `##` headings and never restates the code. Strip every `<…>` placeholder before publishing; the screenshots marker is the one exception. Tick the checkboxes that match the real changes.

# 9. Create the PR

1. Title in the repo's convention, under 80 characters.
2. `overbridge pr ship --title "<title>" -F <body file>` creates it as a **draft** (`--ready` only when the user says so; without asking when you own the repo) after pushing, and edits it when it exists. A stacked branch goes through the same call (`gh stack submit` inside; see `stacked.md`). If the session's instructions specify a PR-body footer, end the body with exactly that line.
3. **Record it.** `pr ship` does (`overbridge pr <repo>`); run that by hand only after moving between layers of a stack, so `overbridge status` and claim checks know the PR belongs to this workspace.
4. `pr ship` reads the body back and fails with `step: "readback"` when a section was dropped. Attach screenshots first (step 7) so they are in the body you send.
5. `pr ship` keeps a copy for the artifacts view (`steps` shows `artifact`).
6. If the repo has a counterpart PR in another repo (a frontend change and its e2e tests, an API and its client), name each in the other's description at the very top, in full `owner/repo#number` form, and say which one carries the change. Keep both honest as things move.
7. Report the PR as a link and confirm: draft or ready, base branch, and what the screenshots ended up as (N images, or the reason there are none).
