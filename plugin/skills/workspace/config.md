# Repo config

Each repo can carry an `overbridge.yml` (work-item provider, apps, check commands, review, ide). Read it with `overbridge config show [dir]` or `overbridge config get <key> [dir]`.

- A repo with a `shell` key has a dev shell. Run its tools as `overbridge shell <repo> -- <cmd>` (without the key, the command runs as it is).
- Run `commands.lint`, `typecheck`, `test` and `build` as `overbridge check <repo> -- <cmd>`. It queues them across workspaces and runs several at once while the CPU and load allow, in the same dev shell.
- `overbridge app` lists the apps the repo declares. `overbridge app <id> start|stop|restart|status|log` runs them.
- `mcp__overbridge__item_from_branch` names the work item of the current branch, or prints `null` (exit 0) when the branch names none.
- The window shows this state. Do not edit `.overbridge/` under the workspaces root by hand.

## Check commands

- One check is one command. Queue chained commands as separate checks.
- Pass `--dir <path>` (relative to the repo's worktree) instead of a `cd`.
- Never pipe or wrap a check: `set -o pipefail`, `bash -c` and `| tail` are refused.
- Shape the output with `--quiet` (one line on a pass, the last 40 lines of a failure), `--tail <n>` or `--grep <regex>`. Put the flag before `--`. These keep the exit code.
- Run package bins (`nx`, `vitest`, `eslint`, `tsc`) by name, without `npx` or `sh -c`.

## Scope

- Run the narrowest check first (the changed spec file or one project). Widen only once it passes.
- After a failure, rerun only what failed, never the full set.
- Scope every run to what the branch changed: one file, one project, or the repo's affected-only mode. Examples are `nx affected -t <target> --base=origin/<base>` and `vitest run --changed origin/<base>`.
- `<base>` is the PR's base: the stack base on a stacked layer, else the default branch. If the layer below is not on origin yet, use its local branch name.
- CI runs the full suite. `overbridge check` refuses an unscoped run:
  - `nx run-many` with no `-p`, a `-p` list over the cap, or a `*`/`tag:` pattern
  - `nx affected --all`
  - a `test`/`test:unit` target, or a vitest or jest run, with no `--changed`, `--related` or spec file path
  - `--skip-nx-cache`
  - under `check-scope.lint: changed`, a lint of whole projects. Run `overbridge check <repo> --changed --targets lint`
- If it refuses the repo's configured command, scope that command as the message says. Add `--changed origin/<base>` (after `--` for a package script) or the changed spec paths; a refused whole-project lint takes only the `--changed --targets lint` form above. Do not work around the check.

## Queue and cache

- The `check-queue` key sets the CPU and load limits (`max-cpu-percent`, `max-load-percent`), `max-parallel`, `skip-queue-seconds`, `bin-dirs`, `stall-seconds` and `wait-seconds`.
- The time limit `timeout-seconds` (default 120) is set only in the root `config.yml`. A repo file's value is ignored, and `--timeout-seconds` can only lower it.
- A check whose own last passing runs took under `skip-queue-seconds` (default 10) starts at once. A heavy check needs every kept run that quick.
- A check that passed on the same content is not rerun.
- A check that failed on the same content within the last 10 minutes is replayed, not rerun. The result says `unchanged since last run` and gives the last lines of its output. Fix the code and rerun. If the cause is outside the tree (an install, a service, a flaky test), pass `--fresh`.
- `--force` skips both caches.
