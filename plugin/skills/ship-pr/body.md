# 8. Fill the PR body

`ext: pr-body` (the PR body and title).

Use **`TEMPLATE.md` in this skill's directory** in every repo, in place of the repo's own `PULL_REQUEST_TEMPLATE.md`, unless the repo's `CLAUDE.md` says otherwise. Read it and follow its filling rules:

1. The core: why, change bullets unless the PR is small, and **Risk** when it applies.
2. The type block, picked by the PR's type, then the `<!-- receipts -->` marker when step 5c wrote a manifest.
3. The closing line.

Then check the filled body, footer included, and fix every entry in `problems` before `mcp__overbridge__gh_pr_create` or any body edit:

```sh
overbridge pr body --check --type <feat|fix|perf|refactor|deps|docs|chore|test|ci> --body-file - <<'EOF'
<filled body>
EOF
```

It prints `{"ok":…,"problems":[…]}` and exits 1 on a problem. It checks placeholders, headings, checklists, empty labels, the why, the bullet and sentence limits, colons and semicolons inside a sentence, the dependency block and where the closing line sits.

# 9. Create the PR

1. Title in the repo's convention, 72 characters or fewer (aim for 50; the guard refuses a longer one).
2. Create it as a **draft** unless the user says it is ready (without asking when you own the repo or `localReview` is false):
   ```sh
   overbridge gh pr create --draft --title "<title>" --body "$(cat <<'EOF'
   <filled template>
   EOF
   )"
   ```
   If the session's instructions specify a PR-body footer, end the body with exactly that line. A stacked branch uses `gh stack submit` instead (see `stacked.md`).
3. **Record it.** `mcp__overbridge__pr_record {"repo": "<repo>"}` so `mcp__overbridge__status` and claim checks know the PR belongs to this workspace. On a stack, run it after submitting and after moving between layers.
4. If there are receipts, publish them now (step 7). Then read the body back (`overbridge gh issues "$pr" --body`) and confirm what landed matches what you sent. A write can silently drop a section. In an agent session `gh` prints a `gh event listen` hint on stderr (`gh api` too), and `$` in a REPL merges it into stdout. So read a body you will write back with `overbridge gh issues "$pr" --body 2>/dev/null`. After any body edit, call `mcp__overbridge__pr_record {"repo": "<repo>"}`, which removes the hint.
5. Keep a copy for the artifacts view. Pipe the body you sent into `overbridge artifacts add --kind pr-body --title "<PR title>" -` (stdin, so no temp file is left to list twice). Skip it when the command fails; the PR is the record.
6. A repo can have a counterpart PR in another repo (a frontend change and its e2e tests, an API and its client). If it does, name each in the other's description. Put it at the very top, in full `owner/repo#number` form, and say which one carries the change. Keep both honest as things move.
7. Report the PR as a link. Confirm draft or ready, the base branch, and what the receipts ended up as (N published, or the reason there are none).
