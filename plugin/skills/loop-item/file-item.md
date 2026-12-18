# File the item (`--tech-debt` only)

If `OVERBRIDGE_NAME` is empty, **stop**: this must run from a Claude session inside an overbridge workspace. Do not file an item or `cd` anywhere; name the current directory and say so. `overbridge config get project-management.name` must be set (step 1), since `overbridge item create` needs a provider.

**Investigate briefly** (skip this when the caller already hands you the full item body, as `update-library` does) so the item is concrete and the fix well framed:

- Locate the affected code. Use the Explore agent with `model: "sonnet"` for broad searches. No branch is claimed yet, so read the default branch rather than whatever the workspace has checked out: `git fetch origin`, then `git grep <pattern> origin/<default>` and `git show origin/<default>:<path>`. Hand those commands to the Explore agent too.
- Summarise **what** the debt is, **why** it is a problem, and a rough **fix approach**.
- Draft the item body with lettered acceptance criteria (`**A.**`, `**B.**`) and numbered sub-criteria where one criterion has several rules. Every criterion must be something a test, a command or a look at the running app can confirm.
- Size it from what you found. If the investigation could not bound the work, run `scope-item` before filing, and on `SPLIT` or `CLARIFY` stop and wait.

Keep it tight: this is framing, not the implementation. The detailed plan happens in step 5. File without asking.

**Where it runs.** Check what this workspace holds first (`overbridge status`), per the `workspace` skill's affinity table (`../workspace/items.md` from this skill's folder):

- A `task/` claim with no PR, or no claim: file the item and run it here. Step 4 re-binds a `task/` workspace to the item, so nothing is left filed with nowhere to work.
- A claim with an open PR, or local work: the item runs in its own workspace. File it, then give `overbridge start <repo> <id>` instead of continuing here. If the item stacks on this PR (it builds on it), run it here as a new layer with `gh stack add` instead (step 4). Ask once only when it could go either way.

**File it.** `ext: create-item`: use `ext.create-item` from `skill begin` if present (how to file the item). Run the humanizer pass over the body first, if the `humanizer` skill is installed.

```sh
overbridge item create --tech-debt --title "<title>" --body-file - <<'EOF'
<the filled body>
EOF
```

`--tech-debt` files it under the container named by `project-management.tech-debt` in `overbridge.yml`: a parent item id, or `label:<name>` to tag it instead. With that key unset the item is filed with no parent: tell the user, and offer to set the key. Never file a stray tech-debt item by hand with `gh issue create`. Add `--label` only where the repo's convention asks for it.

The command prints `{id,title,url}`. Report the id, title and URL as a link. Read the item back (`gh issue view <id>` or `jira issue view <id>`, per `project-management.name`) and confirm the body landed as sent: a write can silently drop a section. Then carry on with step 2 using the new id.
