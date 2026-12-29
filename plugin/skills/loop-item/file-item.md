# File the item (`--tech-debt` only)

If `OVERBRIDGE_NAME` is empty, **stop**: this must run from a Claude session inside an overbridge workspace. Do not file an item or `cd` anywhere; say so and name the current directory. `mcp__overbridge__config_get {"key": "project-management.name"}` must be set (step 1), since `mcp__overbridge__item_create` needs a provider.

**Investigate briefly** (skip when the caller hands you the full item body, as `update-library` does):

- Locate the affected code. Use the Explore agent with `model: "sonnet"` for broad searches. No branch is claimed yet, so read the default branch rather than whatever the workspace has checked out. Run `git fetch origin`, then `git grep <pattern> origin/<default>` and `git show origin/<default>:<path>`. Hand those commands to the Explore agent too.
- Summarise **what** the debt is, **why** it is a problem, and a rough **fix approach**.
- Draft the item body with lettered acceptance criteria (`**A.**`, `**B.**`) and numbered sub-criteria where one criterion has several rules. Every criterion must be something a test, a command or a look at the running app can confirm.
- Size it from what you found. If the investigation could not bound the work, run `scope-item` before filing, and on `SPLIT` or `CLARIFY` stop and wait.

This is framing, not implementation: the detailed plan is step 5. File without asking.

**Where it runs.** Check what this workspace holds first (`mcp__overbridge__status`), per the `workspace` skill's affinity table (`../workspace/items.md` from this skill's folder):

- A `task/` claim with no PR, or no claim: file the item and run it here. Step 4 re-binds a `task/` workspace to the item, so nothing is left filed with nowhere to work.
- A claim with an open PR, or local work: the item runs in its own workspace. File it, then give `mcp__overbridge__start {"repo": "<repo>", "ids": ["<id>"]}` instead of continuing here. If the item stacks on this PR (it builds on it), run it here as a new layer with `gh stack add` instead (step 4). Ask once only when it could go either way.

**File it.** `ext: create-item`: use `ext.create-item` from `skill begin` if present (how to file the item). Write it by the `writing` skill (`../writing/SKILL.md`).

```sh
overbridge item create --tech-debt --title "<title>" --body-file - <<'EOF'
<the filled body>
EOF
```

`--tech-debt` files it under the container named by `project-management.tech-debt` in `overbridge.yml`: a parent item id, or `label:<name>` to tag it instead. With that key unset the item is filed with no parent: tell the user, and offer to set the key. Never file a stray tech-debt item by hand. Add `--label` only where the repo's convention asks for it.

The command prints `{id,title,url}`. Report them as a link. An `armada` field means the armada starts the item: stop here, and do not start, stack or run it. Read the item back (`overbridge gh issues <id> --body` or `jira issue view <id>`, per `project-management.name`). Confirm the body landed as sent: a write can silently drop a section. Then carry on with step 2 using the new id.
