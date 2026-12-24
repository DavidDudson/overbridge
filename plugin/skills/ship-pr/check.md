# 3. Check the change

Verify once per push, after every edit for that push is done (tests written, review fixes applied), never after each edit or fix turn. Fix failures before committing.

```sh
overbridge config get commands.typecheck
overbridge config get commands.lint
overbridge config get commands.format
overbridge config get commands.test
```

An unset key means the repo has no such command: say so rather than guessing. Run the cheap affected typecheck, lint and format first and the slow test run last, so a failure stops early. Scope every run to what the branch changed: one file, one project, or the repo's affected-only mode (such as `nx affected -t <target> --base=origin/<base>` or `vitest run --changed origin/<base>`, where `<base>` is the PR's base: the stack base on a stacked layer, else the default branch; the local branch of the layer below when it is not on origin yet). CI runs the full suite, and `overbridge check` refuses an unscoped run: `nx run-many` with no `-p`, a `-p` list over the cap or a `*`/`tag:` pattern, `nx affected --all`, a `test`/`test:unit` target or vitest or jest run with no `--changed`, `--related` or spec file path, and `--skip-nx-cache`. When it refuses the repo's configured command, scope that command as the message says (add `--changed origin/<base>`, after `--` for a package script, or the changed spec paths) rather than working around the check. Follow the repo's `CLAUDE.md` for how to scope a run.

Run each through the check queue: `overbridge check <repo> -- <command>`. To run lint, typecheck and test for everything the branch changed in one call, use `overbridge check <repo> --changed [--base <ref>]`: it runs every target to the end and prints one table, the failures by file and the exact command that reruns only what failed (exit 124 or 137 still mean time limit or stall). Exit 124 means it hit the hard time limit: split it into smaller, tighter-scoped checks and run each, and report it only when one file or one project still hits the limit. Exit 137 means it stopped using CPU and 75 that no turn came: report it rather than retrying in a loop.

## Push back on what is missing

Start from this PR's criteria in `acs.open` of `overbridge task status --json`; one resolved `blocked` on a later stack layer is not this PR's to deliver. Resolve each criterion the change delivers as `done`, with the test in `--note`; what stays open is unfinished. "Ship anyway" from the user resolves that criterion `skipped`, with their reason.

Before committing, hold the change against the item's ACs, the plan's test conditions, and the variations it spans. Finish each, or leave it for the pre-push report:

- **Untested** (an AC, a planned test condition, or a variation with no automated test): write the test at the cheapest level that proves it. Testing by hand does not count.
- **Unmet** (an AC the code does not deliver, behaviour that differs from what the item asks, a performance target missed or not measured, a test you cannot write): fix it when the fix is clear and in scope, else leave it open.

**Pre-push report.** Before the first push (step 6), list in the chat each untested case with the test that now covers it, and each unmet item with what finishing it takes. With anything unmet, stop and ask the user; push only once it is done, or they say to ship anyway. The report goes in the chat only, never in the PR body, a PR comment or a review reply. Never write "gap" in it.
