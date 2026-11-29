# Rules every persona shares

Each `persona-*` skill adds its own guard, scope commands, rules, severity tiers, `category` and JSON line to these. A `mob-review` run points the subagent here with an absolute path (`<MOB>/persona-common.md`, see `spawn.md`); a persona run on its own reads it through the link in its `SKILL.md`.

## Scope

**If the caller handed you a patch file, read that. Do not run git.** That patch *is* the review scope. Run the persona's commands only when no patch was given, or when you need something a patch cannot show: surrounding lines of a changed file, or a file the diff does not touch. Use the repo's default branch in place of `origin/main` if it differs. Review only added or changed lines.

## Output

Verify every finding against the changed lines. No speculation. Call `ReportFindings` once, most-severe first:

- `summary`: prefix the tier, such as `[Change Requested]`, `[Nit]` or `[Future]`.
- `category`: the persona's own. `file`/`line`: the changed line. `failure_scenario`: the concrete failure and the fix.
- Zero findings is a valid result: call with an empty array.

**Code references.** Code you cite that is not a changed line of this diff must be a markdown link to that line on the default branch. The format and how to get the line numbers are in [code-references.md](code-references.md); skip it when the caller's prompt already gave them.

**When `mob-review` (or any caller) asks for JSON:** do NOT call ReportFindings. Return only the persona's JSON line, in the shape its `SKILL.md` shows, with `detail` and `suggestion` in place of `failure_scenario`.
