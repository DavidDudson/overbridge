## Step 0: Run the panel in a clean thread

The panel is cheap; the thread it runs in is not. Reviewing a diff needs the diff, the item and the repo, not the conversation that produced the change. Run at the tail of an implementation session, the panel pays for that whole history on every orchestration turn (spawns, persona reports, fixes, verification, re-review).

- **Arriving from a session that just wrote the code** (`loop-item`) → the implementation is committed. Tell the user the panel will cost several times more here than in a fresh thread, and offer `/clear` then `/mob-review` with a one-paragraph summary of what the commits don't show (changes from the plan, checks skipped).
- **Already in a fresh or short thread** (a review by handle, a session opened to review) → straight to Step 1 (`scope.md`).
- **User declines** → run anyway. Say once that it will cost several times more, then drop it.

Step 6.3's re-review round is the most expensive part for the same reason: it lands at the deepest context.
