# Close fully

Only when `closeFully.on` is true. The PR never leaves its item open: no `Refs` or `Part of` wording, and no PR that closes only part of an item. The one exception is an unattended run with unfiled drafts (step 2).

1. At step 3, list what is unfinished:
     - Acceptance criteria the diff does not meet.
     - Unticked task-list boxes on the item.
     - "follow-up" or TODO notes in the commits, review threads and item comments.
     - Slices a `SPLIT` from `scope-item` left over.

   If there are none, nothing else changes.
2. For each, draft one self-contained ticket. Give it a title, context that links the item and this PR, and the exact remaining acceptance criteria. Add the repo's labels and a "follows <item>" line. Pass the item's parent as `--parent` only when the parent's goal is unmet without the ticket. An improvement or new idea gets no parent, so the parent can finish. Show the batch with `AskUserQuestion`. File each approved one with `overbridge item create --title <t> --body-file - [--parent <p>] [--label <l>]`, the provider's own CLI behind it (GitHub or Jira). Never file without that approval. In a run nobody attends (a watch task), file nothing and never put a draft in the PR. Record each draft as a task resolved `blocked`, with the draft in `--note`, and list it in the summary. Then skip items 3-5 of this list and write `Refs <item>` in place of `Closes`, so the item stays open.
3. File before step 8, so the body can link every ticket: one `**Follow-up:**` line each (`TEMPLATE.md`).
4. Edit the item so no box is left unticked on it. Tick what the PR covers, and turn each moved box into a link to its ticket (`- [x] <criterion> (moved to #<n>)`). Resolve a moved criterion's task `skipped`, with the ticket in `--note`.
5. Close the item. GitHub: `Closes #<n>` at the end of the body. Jira: the key goes in the PR title or commit body; the done transition is the merge flow's `overbridge item close`.
6. An epic with open children is never closed: close the child this PR implements. On a stack only the top layer's body carries `Closes`; lower layers name the item without a closing keyword.
7. A PR closed without merge closes nothing. Name the follow-ups it filed to the user, so they keep or close them.
