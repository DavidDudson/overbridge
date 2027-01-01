# One workspace per item

A workspace is named for its work item (`ENG-123`, `gh-app-12`, or the ticket title), and its claim, not its name, says which item it holds. To start a different item, do not switch this workspace. `mcp__overbridge__start {"repo": "<repo>", "ids": ["<id>"]}` makes the item's own workspace and tab, and its agent runs `loop-item`.

Related work stays here. A workspace on a `task/` branch with no PR filed a ticket, or spiked. There, `mcp__overbridge__start {"repo": "<repo>", "ids": ["<id>"]}` re-binds it to the item instead. The task branch's commits and uncommitted work move onto the item's branch. `--here` does the same from any clean claim.

## Names

- A workspace name is used once. A name that a workspace holds or held, or that names a branch (`x` or `task/x`), goes to no new workspace.
- `start` and the watch then take `<name>-<4 hex>` (`gh-app-5-3f9a`). `new <name>` and `admin start <name>` refuse.
- Only a live workspace that already claims the item is joined.
- The item's branch is `proposedBranch` in `item brief` (the repo's `project-management.branch` template).
- A branch that exists and that no workspace claims is never reused, even with an open PR. It gets a time stamp: `<id>-<type>-<slug>-<stamp>`. To carry on such a PR, use `mcp__overbridge__checkout {"repo": "<repo>", "ref": "#<pr>"}`.
- `branch.unique` in `overbridge.yml` sets this: `collision` (default), `always`, or `never`, which refuses instead. `overbridge start --unique` stamps once.

Skills (`loop-item`, `update-library`, `ship-pr`) follow one rule when related work comes up:

| Situation | Where it runs |
| --- | --- |
| Another layer of this stack (a split slice, work that builds on this PR) | Here: `gh stack add` / `gh stack up`. Never suggest a new workspace for a layer. |
| This workspace is on a `task/` branch with no PR (it filed the item or spiked it) | Here: `mcp__overbridge__start {"repo": "<repo>", "ids": ["<id>"]}` re-binds it. Ask no question. |
| A follow-up item the user picks up straight away, and this branch has no open PR yet | Here: `mcp__overbridge__start {"repo": "<repo>", "ids": ["<id>"], "here": true}` once the tree is clean and pushed. |
| A follow-up item, but this branch's PR is open | Ask once. The PR keeps this workspace for review fixes, so the default is the item's own workspace (`mcp__overbridge__start {"repo": "<repo>", "ids": ["<id>"]}`). Use `--here` only when the user says to carry on here. |
| An unrelated item, or one another workspace already claims | Its own workspace (`overbridge start`), or the claiming workspace's tab. |

## Removal

- The window shows a Cleanup action once the workspace's PRs are open and nothing is uncommitted or unpushed. A `task/` workspace with no PR and no commits shows it too, as does one with a live cleanup mark and nothing unsaved.
- Wiping a workspace is the user's call. Never run `overbridge rm` yourself.
- A workspace removes itself when the user exits its Claude with every repo clean and pushed.
- Once every PR has merged and nothing is unsaved, overbridge removes the workspace after your turn ends. Commit and push everything before then, or the workspace stays, marked "merged · unsaved work".
