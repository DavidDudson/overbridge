# Stacked PRs (gh stack)

A claim covers a whole [gh-stack](https://github.github.com/gh-stack/) stack: every
layer, every layer's PR. The stack catalog lives in the shared bare repo, so other
workspaces see the stack and cannot check out any of its layers.

```text
mcp__overbridge__checkout {"repo": "<repo>", "ref": "#123"}  # 123 is stacked → runs `gh stack checkout`, claims every layer
```
```sh
gh stack init feat/auth          # start a stack here (from a claimed or detached worktree)
gh stack add feat/api            # new layer on top
gh stack up | down | top | bottom
mcp__overbridge__gh_stack_submit {"auto": true}  # push + open/update every PR (drafts; see ship-pr for `prOpen`)
```
```text
mcp__overbridge__pr_record {"repo": "<repo>"}                                                                                         # claim follows HEAD to the current layer, records its PR
```

Use the `gh-stack` skill for non-interactive flags and the rebase/conflict flow. Merge is a top-panel action.

## Conflicts (exit 3)

`gh stack rebase`, `rebase --upstack`, `push` and `mcp__overbridge__gh_stack_submit` exit 3 when a layer conflicts with its base.
1. Read the exit-3 output: it names the layer and the files. Do not retry the same command.
2. Resolve the files, then `git add <files>` (an unstaged resolved file makes `--continue` exit 3 again).
3. `gh stack rebase --continue`. Repeat for each layer it stops on.
4. `gh stack rebase --abort` restores every layer when the resolution goes wrong.
5. Rebase only when the bottom layer conflicts with the default branch or needs a change from it. A stack whose lower layer merged by squash conflicts on every layer under a plain rebase: run `gh stack sync`, which drops the merged layer.
