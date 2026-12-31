# 4a. Propose changes

Changes of a kind `agent.approvals` marks reach the branch only through the user's approval, via the `propose-changes` skill. `propose_review` shows each in the workspace's diff pane: `y` approve, `n` deny, `c` change, `e` edit. Run it after the checks and the commit and **before** the review panel.

- When `approvals.comments` is `true` (step 1's `mcp__overbridge__ship_prepare`), run `propose-changes` in comments mode first (`comments.md`): it submits the comments worth keeping with `propose_add_comments`.
- Submit with `propose_add` any other change of a marked kind this PR still needs. Make a change of an unmarked kind (by default a README line, a `CLAUDE.md` rule, a skill edit) directly and commit it before the panel. Code is not proposed.
- With open proposals (`propose_status`), call `propose_review` and carry on as `propose-changes` says until `done`. With none, skip the step with no change.
- `propose_review` can come back `closed` or `timedOut` (no one at the pane: a watch-started or unattended run). Then do not wait again and do not apply the changes. Leave them proposed, push the rest, and say in the summary which proposals are still open.

Approved changes are an uncommitted edit, so the panel (which reviews committed work) does not see them. Once the panel is done and before the push (step 6), commit the files `propose_review` listed in `commit` as their own commit, then `propose_clear`. If every proposal was denied, there is nothing to commit.
