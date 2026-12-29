# Claim the branch

Each item gets its own workspace, named for it (`ENG-123`, `gh-app-12`). Stay in the one you are in when the work is
related (the affinity table in the `workspace` skill's `items.md`, `../workspace/items.md` from this skill's folder). Look at `mcp__overbridge__status`:

- **This workspace is already on this item**: `overbridge start` opened it for you. This means `mine` in the brief, or a claimed branch whose `mcp__overbridge__item_from_branch` is `<id>` (`null` means the branch names no item): Go to step 5.
- **This workspace holds no claims** (a fresh `scratch` or by-hand workspace): claim in place.
- **Anything else**: the cases are below. These are a stack, or an item that builds on this workspace's open PR. They are also a `task/` branch with no PR, or a claim for a different item.

Claiming in place:

```text
mcp__overbridge__checkout {"repo": "<repo>", "ref": "<proposedBranch from the brief>"}
```

`overbridge checkout` claims the branch for this workspace and refuses if another workspace holds it.
If it refuses, stop and tell the user which one does. Never use `git switch` or `git checkout`.

The brief never proposes a branch that exists and that no workspace claims. When its `branches` lists such a branch for this item, say so. Ask whether to carry it on (claim that branch instead) or start on `proposedBranch`.

### Other cases

- **This workspace holds a stack**: the item's branch is a layer already. `mcp__overbridge__start {"repo": "<repo>", "ids": ["<id>..."], "stack": true}` built it; `mcp__overbridge__status` shows a `stack` column and the prompt lists the layers. If it is layer 1, go to step 5. For a later layer, run `gh stack up` until HEAD is on its branch. Then call `mcp__overbridge__pr_record {"repo": "<repo>"}` to move the claim, and go to step 5.
  Never `overbridge checkout` or `gh stack init/add` a layer that exists.
- **The item builds on this workspace's open PR**: it is the next layer of a stack here. This applies when the user says "on top of this", or the item depends on the current branch. If the current branch is not in a stack yet, run `gh stack init` on it. Then run `gh stack add <branch>` (the item's branch, `mcp__overbridge__item_branch {"id": "<id>"}`), then `mcp__overbridge__pr_record {"repo": "<repo>"}`, and go to step 5. Never a new workspace for a layer.
- **Its claim is a `task/` branch with no PR** (it filed this ticket, or spiked it): the work continues here. Run

  ```text
  mcp__overbridge__start {"repo": "<repo>", "ids": ["<id>"]}
  ```

  Inside a `task/` workspace it re-binds this workspace to the item. The item's branch is claimed in place from the task branch's HEAD, so its commits and uncommitted changes carry over. The task branch is deleted. If the item branch already existed without its commits, the task branch is kept, with a log line. No new workspace
  or tab. Go to step 5 here. If it refuses (the item is claimed elsewhere), stop and say which workspace holds it.
- **It holds a claim for a different item**: hand off. Run

  ```text
  mcp__overbridge__start {"repo": "<repo>", "ids": ["<id>"]}
  ```

  It creates the item's workspace, claims the item's branch there and opens a new tab in the background
  whose Claude runs `/loop-item <id>`. If the item already has a workspace it starts that workspace's agent if none runs. Tell the
  user which workspace and tab it opened, then **stop**: the plan and the work happen in the new tab, not here.
  If `overbridge start` refuses (the branch or issue is claimed elsewhere), stop and say which workspace holds it.
