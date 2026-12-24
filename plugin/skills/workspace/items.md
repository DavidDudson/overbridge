# One workspace per item

Workspaces are named for the work item they exist for (`ENG-123`, `gh-app-12`). To start a different
item, do not switch this workspace: `overbridge start <repo> <id>` makes the item's own workspace and tab
(its agent runs `loop-item`). Related work stays here: when this workspace is on a `task/` branch with no PR (it filed
a ticket, or spiked), `overbridge start <repo> <id>` re-binds it to the item instead, carrying the task
branch's commits and uncommitted work onto the item's branch; `--here` does the same from any clean claim.

A workspace name is used once: one a workspace holds or held, or that names a branch (`x` or `task/x`), goes to no new workspace.
`start` and the watch take `<name>-<4 hex>` (`gh-app-5-3f9a`); `new <name>` and `admin start <name>` refuse. Only a live workspace that already
claims the item is joined. The item's branch is `proposedBranch` in `item brief` (the repo's `project-management.branch` template). A branch
that already exists and that no workspace claims is never reused, even with an open PR: it gets a time stamp,
`<id>-<type>-<slug>-<stamp>`. To carry on such a PR, use `overbridge checkout <repo> #<pr>`. `branch.unique` in `overbridge.yml` sets this
(`collision` default, `always`, `never`, which refuses instead); `overbridge start --unique` stamps once.

Skills follow one rule when related work comes up (`loop-item`, `update-library`, `ship-pr`):

| Situation | Where it runs |
| --- | --- |
| Another layer of this stack (a split slice, work that builds on this PR) | Here: `gh stack add` / `gh stack up`. Never suggest a new workspace for a layer. |
| This workspace is on a `task/` branch with no PR (it filed the item or spiked it) | Here: `overbridge start <repo> <id>` re-binds it. No question asked. |
| A follow-up item the user picks up straight away, and this branch has no open PR yet | Here: `overbridge start <repo> <id> --here` once the tree is clean and pushed. |
| A follow-up item, but this branch's PR is open | Ask once. The PR keeps this workspace for review fixes, so the default is the item's own workspace (`overbridge start <repo> <id>`); `--here` only when the user says to carry on here. |
| An unrelated item, or one another workspace already claims | Its own workspace (`overbridge start`), or the claiming workspace's tab. |

Once a workspace's PRs are open and nothing is uncommitted or unpushed, the top panel
shows a Cleanup button (a `task/` workspace with no PR and no commits shows it too, as does one holding a live cleanup mark with nothing unsaved); wiping a workspace is the user's call, so never run `overbridge rm` yourself. A workspace
also removes itself when the user exits its Claude with every repo clean and pushed.
Once every PR has merged and nothing is unsaved, overbridge removes the workspace after your turn ends.
Commit and push everything before then. Otherwise the workspace stays, marked "merged · unsaved work".
