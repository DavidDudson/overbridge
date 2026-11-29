## Step 3: Spawn the in-scope personas in parallel

Launch **one subagent per in-scope persona, all in a single message** (multiple `Agent` calls), using the `general-purpose` agent type. The harness runs at most 20 subagents at once and refuses the rest; when the panel plus `code-review` exceeds that, launch the overflow as the first reports come back.

**Model per persona.** A persona reads a bounded diff against a written rubric, so pass `model: "sonnet"` on every `Agent` call *except* these, which stay on the default model because their misses are silent and expensive:

- `persona-security`
- `persona-production-protector`
- `persona-architecture`
- `persona-database` (migration and drop/rename mistakes are one-way)
- `persona-skills` (its defects are relational: it has to read across files)
- `persona-test-design` (a missing test is invisible in the diff: it reasons from the source to conditions nobody wrote, and rates risk)

Local personas default to `sonnet` unless their frontmatter says otherwise.

Ticket context in the prompt is fine. The author's beliefs about behaviour are not facts: pass a claim like "the old component rendered aria-hidden" only as something to verify, or leave it out, because a persona that accepts it as given skips the check its lane exists for.

The built-in persona skills are sibling directories of this skill: set `PERSONAS` to the parent of this skill's base directory (shown when the skill loads) and substitute the absolute path into the prompt (and `<MOB>`, this skill's own base directory, where the contract names `code-references.md`), since a subagent cannot resolve `$SKILL_DIR` or a plugin-relative path. Tell each subagent that inside its persona file `$SKILL_DIR` means the persona's own directory. For a local persona, the path is the one found in Step 2.

Give each the same diff context and this exact contract:

> Read `<PERSONAS>/<persona-name>/SKILL.md` and follow it exactly as a code review of the diff below. **Do NOT call ReportFindings**. Instead, return your result as your final message, as raw JSON only (no prose, no code fences) matching this schema:
> ```json
> {
>   "persona": "<persona-name>",
>   "inScope": true,
>   "findings": [
>     { "severity": "change-requested|nit|future", "category": "<slug>", "file": "path", "line": 123, "summary": "one sentence", "detail": "why it matters / concrete failure scenario", "suggestion": "concrete fix" }
>   ]
> }
> ```
> **Code references.** Cite code that is not a changed line of this diff as a markdown link to that line on the default branch, line numbers from `origin/main`: read and follow `<MOB>/code-references.md`, and put the links in `detail`/`suggestion`.
>
> `line` is the line number in the changed file on the branch (the `+` side of the hunk), never a line number within `diff.patch`.
>
> If your guard says you are out of scope, return `{"persona":"<persona-name>","inScope":false,"findings":[]}`. Only report findings you have verified against the actual changed lines. No speculation. Stay strictly in your lane; another persona covers everything outside it.
>
> Diff scope: branch vs `origin/main`, already computed: **do not recompute it**.
> - Full patch: `<SCRATCH>/diff.patch`
> - Changed files: `<SCRATCH>/files.txt`
>
> Read the patch from that file: whole, or one file's section at a time with `awk '/^diff --git/{p=0} /^diff --git.*<path>/{p=1} p' <SCRATCH>/diff.patch`. Re-running `git diff` costs the panel the same bytes once per persona, so only do it if you need context the patch cannot give you: surrounding lines of a changed file, or a file the diff does not touch.

For `persona-ac-check`, also give the work-item id (from the branch or PR title) and the PR number if there is one.

**Built-in `/code-review`, same message.** Alongside the personas, spawn one more `general-purpose` subagent on the **default model** (correctness misses are silent, like security's) that runs Claude's own review:

> Invoke the `code-review` skill via the Skill tool with args `medium <branch>` (the branch under review, compared against `origin/main`; the diff is also at `<SCRATCH>/diff.patch`). Follow it as a **review only**: no `--fix`, no `--comment`, no edits. **Never write to the working tree or index**: no `git checkout`/`restore`/`stash`/`reset`/`switch`, since the orchestrator may hold uncommitted fixes there. To see another revision, read it with `git show <rev>:<path>`. **Do NOT call ReportFindings**: when the skill reaches its reporting step, return raw JSON only (no prose, no code fences) using the persona schema above with `"persona": "code-review"`. If the skill runs its review in the background, wait for that run to finish before returning: an empty report sent while it is still running reads as a clean result. Map severity: a correctness bug (`CONFIRMED`, or a `PLAUSIBLE` one with a concrete failure scenario) → `change-requested`; a reuse/simplification/efficiency cleanup → `nit`; drop anything else speculative. `detail` = the failure scenario, `suggestion` = the fix. Any code it cites outside the changed lines must be a markdown link to that line on the default branch on GitHub, with line numbers taken from `origin/main` (same rule as the personas).

Skip `code-review` when `review.exclude` lists it. Medium is deliberate: at low/medium the skill keeps to fewer, high-confidence findings, which suits a panel already full of specialists. Don't raise it without the user asking.

