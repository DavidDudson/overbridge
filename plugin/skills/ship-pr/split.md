# Splitting an oversized branch

Turn one big branch into a stack of smaller PRs, one slice per layer. The `-presplit-backup` branch keeps history recoverable, so state the plan and build it without waiting. Stop to ask only in two cases. These are: a slice cannot be drawn at file boundaries (a hunk-level split), or the user's own plan conflicts with the dependency order. The `gh-stack` skill covers the generic mechanics.

1. **Preconditions.** `gh stack` installed (see `stacked.md`). A clean tree: commit uncommitted work onto the source branch first, never split a dirty tree. Then:
   ```sh
   SRC=$(git branch --show-current)
   BASE_REF=origin/<default>          # or origin/<lower-stack-branch> when SRC is already part of a stack
   git fetch origin --quiet
   git diff --merge-base "$BASE_REF" HEAD --stat
   git branch -f "${SRC}-presplit-backup" HEAD
   ```
   Tell the user the backup branch name. Keep it until they say the stack is good.
2. **Get the plan.** Use the user's plan if they gave one (layers and which files go where). Otherwise propose bottom→top slices yourself, with branch names, per-slice file scope and dependency order (`mcp__overbridge__review_plan` gives the changed-line count as `size`). Put groundwork (types, helpers, refactors) at the bottom and behaviour on top; a lower layer never imports from a higher one. Then call `mcp__overbridge__stack_policy {"layers": "<branch>:<lines>:<files>,..."}` over them. Build its `plan` (slices merged, split or squashed to `max-depth`) and `steps`, not your own sizes.
3. **Normalise to file boundaries.** Each layer owns a **disjoint set of whole files**. A plan that needs two layers to touch the same file is a hunk-level split. Keep those files in one layer, or tell the user that layer needs manual `git add -p` staging. Every changed file lands in exactly one layer, verified against `git diff --merge-base "$BASE_REF" HEAD --name-only`.
4. **State** the layers, branch names, file→layer map and the resulting diagram, then build.
5. **Build bottom→top.** Check paths out of the source with `git restore`, which the guard allows, not `git checkout <ref> -- <path>`. `git restore --source` cannot record a deletion, so this helper removes what the source deleted:
   ```sh
   bring_in() {
     for f in "$@"; do
       if git cat-file -e "$SRC:$f" 2>/dev/null; then
         git restore --source "$SRC" --staged --worktree -- "$f" || { echo "bring_in: failed to restore $f" >&2; return 1; }
       else
         git rm -q --ignore-unmatch -- "$f" || { echo "bring_in: failed to remove $f" >&2; return 1; }
       fi
     done
   }
   ```
   Renames are a delete plus an add: put both paths in the same layer.
   ```text
   mcp__overbridge__checkout {"repo": "<repo>", "ref": "<L1-branch>"}  # new branch from origin/<default>; the claim moves from SRC to L1
   ```
   ```sh
   gh stack init                                 # adopt L1 as the bottom of a new stack (see the gh-stack skill for flags)
   bring_in <L1 files>
   git commit -m '<L1 subject: Commit style, with the item id of this slice>'
   gh stack add "<L2-branch>"
   bring_in <L2 files>
   git commit -m '<L2 subject>'
   ```
   Repeat to the top. When the source was already part of a stack, build on `origin/<lower-stack-branch>` instead. A hunk-level layer (only if unavoidable):
   1. Run `bring_in <file>`, `git add -p <file>` and commit.
   2. Run `git restore -- <file>` to discard the unstaged hunks before `gh stack add`.
   3. In the layer that owns the rest, run `bring_in` again and take the whole file.
6. **Verify.** `gh stack view` shows the chain, and no lower layer imports a symbol a higher layer defines. If one does, the plan is inverted: re-slice. The top of the stack must have the same tree as the source:
   ```sh
   git diff "<Ln-branch>" "$SRC" --stat     # expect empty
   ```
   Non-empty means a file was missed or misassigned. Fix the layer before submitting; never open PRs on an incomplete split.
7. **Submit.** Run `mob-review` (step 5) on each layer, bottom first, against the layer below. When it commits fixes on a layer, run `gh stack rebase --upstack` from that layer before reviewing the next. The step 6 tree check no longer holds once fixes land. Then run step 5a on each layer when `preCommit` is set, and step 5d on each layer. Then run the lower-branch checks from `stacked.md` when the stack sits on an existing branch. Then run `gh stack push` and `mcp__overbridge__gh_stack_submit {"auto": true}` (adding `--open` or readying new PRs as `stacked.md`, "Submit", says for `prOpen`). Fill every layer's description from the template, scoped to that layer. With `commitSubject` set, then set each layer's PR title to the filled template with that layer's item id (`SKILL.md` → Commit style), with `mcp__overbridge__gh_pr_edit`. Call `mcp__overbridge__pr_record {"repo": "<repo>"}`. Report the bottom→top list of PR links, which is the base of which, and that the bottom PR merges first.
8. Request Copilot and, where the repo uses it, CodeRabbit (step 11) on each PR, bottom first. Then stop: the watch follows every PR of the split.
