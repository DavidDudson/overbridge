# Stacked PRs (gh stack)

A claim covers a whole [gh-stack](https://github.github.com/gh-stack/) stack: every
layer, every layer's PR. The stack catalog lives in the shared bare repo, so other
workspaces see the stack and cannot check out any of its layers.

```sh
overbridge checkout <repo> #123          # 123 is stacked → runs `gh stack checkout`, claims every layer
gh stack init feat/auth          # start a stack here (from a claimed or detached worktree)
gh stack add feat/api            # new layer on top
gh stack up | down | top | bottom
gh stack submit --auto           # push + open/update every PR
overbridge pr <repo>                     # claim follows HEAD to the current layer, records its PR
```

Only `init`, `add`, `up`, `down`, `top`, `bottom`, `push`, `submit`, `rebase`, `sync` and `view` run here.
The guard blocks the rest: `checkout` bypasses claims, `trunk` puts the workspace on the shared
default branch, and `unstack`, `modify`, `link`, `merge` and `switch` rewrite stacks across
workspaces or are interactive. Ask the user for those (Merge is a top-panel action). Use the
`gh-stack` skill for non-interactive flags and the rebase/conflict flow.
