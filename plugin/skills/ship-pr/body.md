# 8. Fill the PR body

`ext: pr-body` (the PR body and title).

Use **`TEMPLATE.md` in this skill's directory** in every repo, in place of the repo's own `PULL_REQUEST_TEMPLATE.md`, unless the repo's `CLAUDE.md` says otherwise. Read it and follow its filling rules:

1. The core: why, change bullets unless the PR is small, and **Risk** when it applies.
2. The type block, picked by the PR's type, then the `<!-- receipts -->` marker when step 5c wrote a manifest.
3. The closing line.

Then check the filled body, footer included, and fix every entry in `problems` before `mcp__overbridge__gh_pr_create` or any body edit:

`mcp__overbridge__pr_body {"check": true, "type": "<feat|fix|perf|refactor|deps|docs|chore|test|ci>", "body": "<filled body>"}`. Call the tool, not the CLI through Bash.

It returns `{"ok":…,"problems":[…]}`. It checks placeholders, headings, checklists, empty labels, the why, the bullet and sentence limits, colons and semicolons inside a sentence, the dependency block and where the closing line sits.

# 9. Create the PR

1. Title from `commitSubject` when set (`SKILL.md` → Commit style), else in the repo's convention, 72 characters or fewer (aim for 50; the guard refuses a longer one).
2. Create it as `prOpen` says (step 1), unless the user says otherwise. `ready`: pass `draft` as `false`. `draft` or `ready-on-green`: keep it `true`; for `ready-on-green`, put `<!-- ready-on-green -->` on its own line in the body and never mark the PR ready yourself, the server does once its checks pass. When the user wants it held as a draft, leave that line out. Do not ask first when you own the repo or `localReview` is false:
   `mcp__overbridge__gh_pr_create {"draft": true, "title": "<title>", "body": "<filled template>"}` (add `in` when the workspace holds several repos).
   If the session's instructions specify a PR-body footer, end the body with exactly that line (none with `attribution: false`). A stacked branch uses `mcp__overbridge__gh_stack_submit` instead (see `stacked.md`).
3. **Record it.** `mcp__overbridge__pr_record {"repo": "<repo>"}` so `mcp__overbridge__status` and claim checks know the PR belongs to this workspace. Both calls may print `PR #<n>: pr-label-rules added <labels>` or `overbridge: PR #<n> not labelled: <why>`; repeat those lines in the report. On a stack, run it after submitting and after moving between layers.
4. If there are receipts, publish them now (step 7). Then read the body back live with `mcp__overbridge__gh_api {"endpoint": "repos/{owner}/{repo}/pulls/<pr>", "jq": ".body", "fresh": true}` and confirm what landed matches what you sent. A write can silently drop a section. Read a body you will write back the same way. After any body edit, call `mcp__overbridge__pr_record {"repo": "<repo>"}`.
5. Keep a copy for the artifacts view. Pipe the body you sent into `overbridge artifacts add --kind pr-body --title "<PR title>" -` (stdin, so no temp file is left to list twice). Skip it when the command fails; the PR is the record.
6. A repo can have a counterpart PR in another repo (a frontend change and its e2e tests, an API and its client). If it does, name each in the other's description. Put it at the very top, in full `owner/repo#number` form, and say which one carries the change. Keep both honest as things move.
7. Report the PR as a link. Confirm draft, ready or ready on green, the base branch, and what the receipts ended up as (N published, or the reason there are none).

## Writing the body

- Don't name a personal skill, agent or review tool in a PR body or title; describe outcomes, not tooling. Don't mention manual testing.
- Write the body for the reviewer, about the change, not the process. Say what changed, why and where to look, plainly and with nothing extra. Use "I" only for a judgement call. No author checklist or narrated investigation ("I first thought", "turned out to be", "worth flagging"). Don't revise a claim in place: publish the correct one and delete the wrong one. After review feedback or a red build, rewrite the affected section as though it were always correct. Cut anything that would not change a reviewer's decision (verbatim changelogs, which local check caught what, how the work went).
