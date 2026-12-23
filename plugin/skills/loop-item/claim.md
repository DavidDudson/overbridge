# Claim the branch

Each item gets its own workspace, named for it (`ENG-123`, `gh-app-12`). Stay in the one you are in when the work is
related (the affinity table in the `workspace` skill's `items.md`, `../workspace/items.md` from this skill's folder). Look at `overbridge status`:

- **This workspace is already on this item** (`mine` in the brief, or a claimed branch whose `overbridge item from-branch` is `<id>`; `null` means the branch names no item):
  `overbridge start` opened it for you. Go to step 5.
- **This workspace holds no claims** (a fresh `scratch` or by-hand workspace): claim in place.
- **Anything else** (a stack, an item that builds on this workspace's open PR, a `task/` branch with no PR, a claim for a different item): the cases are below.

Claiming in place:

```sh
overbridge checkout <repo> <proposedBranch from the brief>
```

`overbridge checkout` claims the branch for this workspace and refuses if another workspace holds it.
If it refuses, stop and tell the user which one does. Never use `git switch` or `git checkout`.

The brief never proposes a branch that exists and that no workspace claims. When its `branches` lists such a branch for this
item, say so and ask whether to carry it on (claim that branch instead) or start on `proposedBranch`.

### Other cases

- **This workspace holds a stack** (`overbridge start <repo> --stack <id>...` built it; `overbridge status` shows a `stack`
  column and the prompt lists the layers): the item's branch is a layer already. If it is layer 1, go to step 5. For a
  later layer, run `gh stack up` until HEAD is on its branch, then `overbridge pr <repo>` to move the claim, and go to step 5.
  Never `overbridge checkout` or `gh stack init/add` a layer that exists.
- **The item builds on this workspace's open PR** (the user says "on top of this", or the item depends on the current branch): it is the next layer of a stack here. Run `gh stack add <branch>` (the item's branch, `overbridge item branch <id>`) after `gh stack init` on the current branch if it is not in a stack yet, then `overbridge pr <repo>` and go to step 5. Never a new workspace for a layer.
- **Its claim is a `task/` branch with no PR** (it filed this ticket, or spiked it): the work continues here. Run

  ```sh
  overbridge start <repo> <id>
  ```

  Inside a `task/` workspace it re-binds this workspace to the item: the item's branch is claimed in place
  from the task branch's HEAD, so its commits and uncommitted changes carry over, and the task branch is
  deleted (kept, with a log line, if the item branch already existed without its commits). No new workspace
  or tab. Go to step 5 here. If it refuses (the item is claimed elsewhere), stop and say which workspace holds it.
- **It holds a claim for a different item**: hand off. Run

  ```sh
  overbridge start <repo> <id>
  ```

  It creates the item's workspace, claims the item's branch there and opens a new tab in the background
  whose Claude runs `/loop-item <id>`. If the item already has a workspace it focuses that tab instead. Tell the
  user which workspace and tab it opened, then **stop**: the plan and the work happen in the new tab, not here.
  If `overbridge start` refuses (the branch or issue is claimed elsewhere), stop and say which workspace holds it.
