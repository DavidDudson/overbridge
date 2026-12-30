# 3. Check the change

Verify once per push, after every edit for that push is done (tests written, review fixes applied), never after each edit or fix turn. Fix failures before committing. A failure the default branch shows too is not yours to fix here: don't ask, name it in the pre-push report and carry on. Before the first push there is no `mainFix`: the watch routes one once the PR's checks fail (`../pickup/ci.md`, "Red on the default branch").

```text
mcp__overbridge__config_get {"key": "commands.typecheck"}
mcp__overbridge__config_get {"key": "commands.lint"}
mcp__overbridge__config_get {"key": "commands.format"}
mcp__overbridge__config_get {"key": "commands.test"}
```

An unset key means the repo has no such command: say so rather than guessing. Run `format` with `overbridge fmt <repo>`. It takes no scope: discard what it changed in files the branch does not touch and that had no uncommitted edits before it ran. Run the cheap affected typecheck, lint and format first and the slow test run last, so a failure stops early. Scope every run to what the branch changed: one file, one project, or the repo's affected-only mode. Examples are `nx affected -t <target> --base=origin/<base>` and `vitest run --changed origin/<base>`. `<base>` is the PR's base: the stack base on a stacked layer, else the default branch. When the layer below is not on origin yet, use its local branch. CI runs the full suite, and `overbridge check` refuses an unscoped run:
- `nx run-many` with no `-p`, or with a `-p` list over the cap or a `*`/`tag:` pattern.
- `nx affected --all`.
- A `test`/`test:unit` target or vitest or jest run with no `--changed`, `--related` or spec file path.
- `--skip-nx-cache`.
- Under `check-scope.lint: changed`, a lint of whole projects, `nx affected -t lint` included. Run `overbridge check <repo> --changed --targets lint [--base <ref>]`.

When it refuses the repo's configured command, scope that command as the message says. Add `--changed origin/<base>` (after `--` for a package script) or the changed spec paths. Do not work around the check. Follow the repo's `CLAUDE.md` for how to scope a run.

Run typecheck, lint and test through the check queue: `overbridge check <repo> -- <command>`. To run lint, typecheck and test for everything the branch changed in one call, use `overbridge check <repo> --changed [--base <ref>]`. It runs every target to the end. It prints one table, the failures by file and the exact command that reruns only what failed. Exit 124 or 137 still mean time limit or stall. Exit 124 means it hit the hard time limit: split it into smaller, tighter-scoped checks and run each. Report it only when one file or one project still hits the limit. Exit 137 means it stopped using CPU: report it rather than retrying in a loop. Exit 75 means the check did not start in time. When the message says it is queued and will report back, end the turn and do not rerun or poll it. Otherwise report that, and do not retry in a loop.

## A bug fix proves its spec

On a bug fix, run `overbridge check <repo> --fails-on-base -- <command that runs one changed spec>` for each spec that proves the fix. It passes only when the spec passes on the branch and fails on the merge base (`--base <ref>` names another base, as on a stacked layer). "not proven" is a finding: fix the spec, or name in the pre-push report why no spec can run without the fix. It reads the failed-test line of cargo, vitest, jest, pytest and bun test; another runner is never proven, so say so in the report and leave the spec as it is.

## Push back on what is missing

Start from this PR's criteria in `acs.open` of `mcp__overbridge__task_status`; one resolved `blocked` on a later stack layer is not this PR's to deliver. Resolve each criterion the change delivers as `done`, with the test in `--note`; what stays open is unfinished. "Ship anyway" from the user resolves that criterion `skipped`, with their reason.

Before committing, hold the change against the item's ACs, the plan's test conditions, and the variations it spans. Finish each, or leave it for the pre-push report:

- **Untested**: an AC, a planned test condition, or a variation with no automated test. Write the test at the cheapest level that proves it. Testing by hand does not count.
- **Unmet**: an AC the code does not deliver, or behaviour that differs from what the item asks. It is also a performance target missed or not measured, or a test you cannot write. When the fix is clear and in scope, fix it; else leave it open.

**User-facing material.** When the repo keeps a user changelog or its CI gates a PR on one (its `CLAUDE.md`, rules or workflows say so), the branch carries what it owes before the first push:

- `feat`: the docs change, the changelog entry and the demo.
- Breaking (`!` or `BREAKING CHANGE:`): the entry and a migration guide.

Write what is missing; what you cannot produce is unmet, in the pre-push report. Never call a change a user can see not user-facing. With nothing a user can see, or nothing a user has to do, state the repo's opt-out line in the PR body instead (`TEMPLATE.md`).

**Pre-push report.** Before the first push (step 6), list in the chat each untested and unmet item. Give each untested case with the test that now covers it, and each unmet item with what finishing it takes. With anything unmet, stop and ask the user; push only once it is done, or they say to ship anyway. The report goes in the chat only, never in the PR body, a PR comment or a review reply. Never write "gap" in it.
