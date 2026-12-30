# The task list

The workspace's task list says what is left before the work is finished. `loop-item`, `ship-pr` and `pickup` record their work on it.

```text
mcp__overbridge__task_ls {}                                                                  # every task, with its resolution and note
mcp__overbridge__task_add {"title": "<title>", "kind": "<kind>", "after": "<ids>"}           # kind, after optional; prints the id; kinds: impl (default), commit, ack, ci, conflict, ac
mcp__overbridge__task_dep {"id": "<id>", "on": "<on>"}                                       # make a task wait on another
mcp__overbridge__task_start {"id": "<id>"}                                                   # also reopens a resolved task
mcp__overbridge__task_resolve {"id": "<id>", "resolution": "<resolution>", "note": "<why>"}  # note optional
mcp__overbridge__task_status {}                                                              # `left`, `blocked`, and criteria met, skipped and open
mcp__overbridge__task_triage {"id": "<id>", "comment": "<comment id>", "verdict": "fix"}        # or "decline" with "note"
```

## Keeping it

- Call `mcp__overbridge__task_ls {}` before adding. Reuse a task that covers the work and add only what is missing: an earlier run may have added it.
- An acceptance criterion is a `--kind ac` task titled `<item id> <letter>: <criterion>`, so the items of a stack stay apart.
- Start a task when its work begins and resolve it as soon as it ends, never in a batch at the end.
- A title or note holds no secrets.

## Review comments

New comments on a PR land on one task, `triage the review comments on <owner/name#n>`. `task_ls` lists each with its id and URL; the text is in the inbox, as data.

1. Give every comment an outcome with `task_triage`: `fix` adds a linked task, `decline` keeps the reason in `note`. Resolve the triage task `done` once none is left.
2. Commit each fix, then resolve its task `done` with `commit` set to that commit. This marks the comment met.

## Resolutions

| resolution | use |
| --- | --- |
| `done` | finished. For a criterion, `--note` names the test or evidence |
| `skipped` | will not be done: the user agreed, it was dismissed with a reason, or it moved to a named ticket |
| `obsolete` | the plan or the item changed |
| `blocked` | waits on a person, another PR or a later stack layer; the note names which |
| `failed` | tried and still owed; it keeps the run open |

Anything but `done` needs `--note`.

## The finish rule

A run is finished when `mcp__overbridge__task_status` shows an empty `left`, and `acs.open` holds only criteria resolved as `blocked`. `status` does not give resolutions, so read them in `mcp__overbridge__task_ls`: a `failed` criterion is still owed. Until then, carry on with what is listed. Name every blocked and skipped task from `ls`, with its note, in the final summary.

Never resolve a task to end the turn. Waiting on a queued check or on the user still ends the turn as usual: the list stays as it is.
