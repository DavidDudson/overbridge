# Fix a failed build, push, and stop

Nothing waits on CI: after a push, end the turn. overbridge's watch follows every PR you own (each layer of a stack, each claimed branch). It brings the workspace back with a task when CI fails, a conflict appears, or a review bot comments.

Use this file when the watch woke you for failed CI, or when you need the checks once:

```text
mcp__overbridge__pr_checks {"repo": "<repo>", "pr": "<pr>"}   # the pr_checks tool: one read, never a loop
mcp__overbridge__pr_context {"repo": "<repo>", "pr": "<pr>"}  # each failing check with its log tail, from the cached bundle
```

`<repo>` is the name `mcp__overbridge__status` shows. On a stack, the watch's task names the layer that failed. Move to it with `gh stack up` or `gh stack down`, then call `mcp__overbridge__pr_record {"repo": "<repo>"}` so the claim follows the layer.

- **Gates** are checks that wait for a person (a policy or approval bot, a visual-review check). `ci.gates` in the root `config.yml` lists them as regexes, and `mcp__overbridge__pr_status` reports them apart. Identify new ones by name, and tell the user which you are treating as gates and to add them to `ci.gates`. A pending gate is not a failure: hand the user its link and say it needs their approval. Never rerun it.

Put each failing check on the task list (`../workspace/tasks.md`): `mcp__overbridge__task_add {"title": "<pr> <check>: <class>", "kind": "ci"}`. Skip this if `mcp__overbridge__task_ls` already has it, or has one task for the PR's red CI. Resolve it `done` once its fix is pushed or its rerun requested. Use `blocked` for a gate, naming who approves, and `skipped` for breakage that is not from this branch.

For each failing check, by class (`mcp__overbridge__pr_status` gives it):

- **`fail`** (the log tail shows a merge conflict, type error or test failure from your change): fix it. For a conflict with its base or a fix it needs from there, use the `merge-main` skill on a normal PR. On a stack use `gh stack sync`, never a plain rebase of one mid-stack branch. Read the failing step from `mcp__overbridge__pr_context` (`--fresh` when its `head` is not your `git rev-parse HEAD`). For more, use `mcp__overbridge__ci_logs {"repo": "<repo>", "pr": "<pr>"}` (trimmed, cached; `tail` for more lines; pass `run` or `job` in place of `pr` to read one of them). Never read a raw job log with `gh run view --log` or `gh api .../logs`.
- **`infra`** (a timeout, a 5xx downloading a tool, a lost runner): rerun it with `mcp__overbridge__ci_rerun {"repo": "<repo>", "pr": "<pr>", "check": "<name>"}`. The budget is 2 reruns per check per commit, and the command refuses after that: then treat it as real and surface it.
- **`cancel`** (a person or a newer push stopped the run): check the head SHA is current, then rerun it once with `mcp__overbridge__ci_rerun`. If it stays cancelled, surface it.
- **Red on the default branch** (the same check also fails there: the watch's task says so, or `mcp__overbridge__main_ci {"repo": "<repo>"}` shows it failing, with `logs` true for the failing step; a row "still red and rerunning" counts as red; use `overbridge gh api 'repos/<owner>/<repo>/actions/runs?branch=<default>&per_page=5'` only when it reports no current read): never ask the user what to do, and never `overbridge start` a workspace for it. One workspace owns the fix, the one the watch routed, which `mcp__overbridge__pr_status` names as `mainFix`. A red lower stack layer is not this: fix it on that layer.
  - `mainFix` is this workspace (the folder name): commit and push this branch, call `mcp__overbridge__checkout {"repo": "<repo>", "ref": "fix/<check>"}` (a new branch off the default branch), fix only the break, open it with `ship-pr`, then check this branch out again. Say so in your report.
  - Otherwise, `mainFix` absent included: leave this PR alone for that check, resolve its task `skipped` naming the owner or "no owner yet", and say so in your report. With no watch on the PR (`mcp__overbridge__ship_prepare` prints `watch` false), say that nobody is routed. Run `merge-main` once the default branch is green.
  - Checks that fail for this branch's own reasons are still yours to fix.
- **Unrelated** (an outage affecting every PR): surface it to the user and don't chase it.
- A `fail` you judge a flake (it passes on a rerun): `mcp__overbridge__ci_rerun`, within the same budget.

Then commit, push, and stop. Never declare the build green unless a read shows every non-gate check passed. When you stop after a push, say CI is left to the watch. Never rerun an approval gate hoping it turns green.
