## Step 1: Resolve target and compute the diff scope

Accept an optional argument: a PR number/URL, a branch name, or nothing.

**Run from inside the repo directory of the workspace that holds the work.** The panel reviews one repo's diff; a workspace spanning several repos gets one run per repo. For a PR that isn't checked out here, use `review-pr`, which claims it with `overbridge checkout` first. Never `gh pr checkout` or `git switch`: the workspace guard blocks them and they bypass the claim.

```sh
git fetch origin main --quiet
```

- **No arg / branch:** review the current (or named) branch vs `origin/main`.
- **Stacked PR** (`gh pr view --json baseRefName` is not `main`): review vs `origin/<baseRefName>`. A base the caller named wins, PR or not. For a layer with no PR yet and no named base, use the branch below it in `gh stack view`. Use either as given, the local branch with no `origin/` prefix (it may not be pushed yet). That ref replaces `origin/main` in every `git diff` below and in what the personas and `code-review` are told. The base branch's commits are its own PR's to review.
- **PR number/URL:** the branch must already be checked out through `overbridge checkout <repo> '#<n>'`. If it isn't, run `review-pr` instead.

Compute the changed-file list and the diff **once, to disk**, and hand every persona those paths instead of a command each one re-runs. Use the session's scratchpad directory when the system prompt names one, else `${TMPDIR:-/tmp}`:

```sh
SCRATCH="${TMPDIR:-/tmp}/mob-$(git rev-parse --abbrev-ref HEAD | tr / -)-$(git rev-parse --short HEAD)"
mkdir -p "$SCRATCH"
git diff --name-only --merge-base origin/main HEAD > "$SCRATCH/files.txt"
git diff        --merge-base origin/main HEAD > "$SCRATCH/diff.patch"
git diff --stat --merge-base origin/main HEAD | tail -1
cat "$SCRATCH/files.txt"
```

The path is keyed by branch **and sha**, so a re-review round after a fix commit computes its own patch and never reads a stale one.

**Read `scope-cases.md` before going on when** the branch has no commits ahead of `origin/main` but the working tree is dirty (review the working tree), `git rev-list --count HEAD..origin/main` is non-zero (branch behind `main`), or the branch has a PR (it holds the Copilot-comment capture that Step 4 reads). On a clean, current branch with no PR, skip it.

If `files.txt` is empty, report "no changes vs origin/main" and stop.

**Once per state.** If this session already ran the panel on this `HEAD` tree (`git rev-parse HEAD^{tree}`), or the only commits since that run are the panel's own fix commit, say so and stop instead of rerunning.

**Never print the patch body into this thread.** The orchestrator needs the file list (Step 2 guards, `panel.md`) and the `--stat` line (size); the personas read `diff.patch` themselves. A diff pasted here is re-sent on every remaining turn.

Also record **whose code this is**, since it decides whether Step 6 (`apply.md`) may apply fixes:

```sh
git config user.email                                                       # you
git log --format='%ae' $(git merge-base origin/main HEAD)..HEAD | sort -u   # branch authors
```

**Own code** = every commit on the branch is authored by the current git user. Anything else (another author's commit, or a PR picked up from someone else) is **someone else's code**. When in doubt, treat it as someone else's.
