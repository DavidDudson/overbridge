# Step 1 cases

Run-conditional parts of Step 1 (`scope.md`), read from `mcp__overbridge__review_plan`'s output.

**Uncommitted work** (`scope.mode` is `working-tree`). The plan diffs the working tree against the base (staged and unstaged) and suffixes the scratch dir with `-wt`. Step 6 then can't make a separate fix commit; leave the fixes in the working tree and say so.

**Branch behind its base** (`behind` is present). A merge-base diff still carries commits that already landed on the base by squash merge, so the panel would review code that is not this PR's change. `behind.mergeSmaller` is true when the diff a merge would leave (`behind.afterMerge` changed lines) is clearly smaller than the branch's (`behind.lines`). Then stop and offer to run `merge-main` first (own code, if that skill is installed; otherwise a plain merge) or tell the author (someone else's), then run the plan again. `behind.conflicts` is part of the offer. When it is not smaller, carry on.

**What Copilot already said** (`copilot` above 0). The panel never re-reports an issue a bot reviewer already raised on the PR. The plan saved every Copilot comment, resolved and outdated ones included, review bodies too (Copilot lists its low-confidence comments there with a file and line instead of posting them inline), to `scope.dir/copilot.jsonl`. Don't print the file here; Step 4 (`aggregate.md`) reads it.
