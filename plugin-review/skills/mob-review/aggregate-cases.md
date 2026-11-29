# Step 4 cases

Run-conditional parts of Step 4 (`aggregate.md`): the Copilot review-body drop runs before triage, the stack check after it.

**Drop what a Copilot review body raised.** `copilotBodies` above 0: read the bodies in `<SCRATCH>/copilot.jsonl` (the lines with a null `path`) and drop every remaining finding Copilot covered: same file, same underlying problem however worded, whatever the severity. A finding on the same line about a different problem stays. When unsure, drop it. Add the count per persona to the Copilot line under the Step 5 table.

**Check the rest of the stack.** When PRs are stacked above this branch, a later one may already fix a finding. Walk up from this branch:

```sh
gh pr list --base <branch> --state open --json number,title,url,headRefName   # repeat with each headRefName until empty
```

(`gh stack view` shows the same chain.) None above → skip. Otherwise fetch the top of the stack (every tip, if the chain forks) and read each remaining finding's cited code there (`git show origin/<top headRefName>:<file>`), following a rename or move. Check the problem, not only the line:

- Fixed higher in the stack → drop it, and note `fixed in <PR title>` for the Step 5 table.
- Partly fixed, or fixed in a way that still fails → keep it and add one clause to `detail`: what the later PR changes and what is still wrong.
- Not touched → keep it as it is.

A PR below this one gets its own review; don't check it.
