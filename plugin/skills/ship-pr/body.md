# 8. Fill the PR body

`ext: pr-body` (the PR body and title).

Use **`TEMPLATE.md` in this skill's directory** in every repo, in place of the repo's own `PULL_REQUEST_TEMPLATE.md`, unless the repo's `CLAUDE.md` says otherwise. Read it and follow its filling rules:

1. The core: why, change bullets, **Verified**, and **Risk** or **Assumptions** when they apply.
2. The type block, picked by the PR's type. Screenshots keep the `<!-- screenshots -->` marker until the images exist.
3. The acceptance criteria link and the closing line.

Build the acceptance criteria page from the criteria in `overbridge task status --json`, so it matches the list. Take only those of the item and layer this PR covers, and leave out any that `overbridge task ls --json` shows as `obsolete`.

Strip every `<…>` placeholder before publishing; the screenshots marker is the one exception.

# 9. Create the PR

1. Title in the repo's convention, 72 characters or fewer (aim for 50; the guard refuses a longer one).
2. Create it as a **draft** unless the user says it is ready (without asking when you own the repo):
   ```sh
   gh pr create --draft --title "<title>" --body "$(cat <<'EOF'
   <filled template>
   EOF
   )"
   ```
   If the session's instructions specify a PR-body footer, end the body with exactly that line. A stacked branch uses `gh stack submit` instead (see `stacked.md`).
3. **Record it.** `overbridge pr <repo>` so `overbridge status` and claim checks know the PR belongs to this workspace. On a stack, run it after submitting and after moving between layers.
4. Attach screenshots now if there are any (step 7), then read the body back (`gh pr view "$pr" --json body`) and confirm what landed matches what you sent. A write can silently drop a section. In an agent session `gh` prints a `gh event listen` hint on stderr (`gh api` too), and `$` in a REPL merges it into stdout: read a body you will write back with `gh pr view "$pr" --json body -q .body 2>/dev/null`, and run `overbridge pr <repo>` after any body edit, which removes the hint.
5. Keep a copy for the artifacts view: pipe the body you sent into `overbridge artifacts add --kind pr-body --title "<PR title>" -` (stdin, so no temp file is left to list twice). Skip it when the command fails; the PR is the record.
6. If the repo has a counterpart PR in another repo (a frontend change and its e2e tests, an API and its client), name each in the other's description at the very top, in full `owner/repo#number` form, and say which one carries the change. Keep both honest as things move.
7. Report the PR as a link and confirm: draft or ready, base branch, and what the screenshots ended up as (N images, or the reason there are none).
