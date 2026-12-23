# The task list

The workspace's task list says what is left before the work is finished. `loop-item`, `ship-pr` and `pickup` record their work on it.

```sh
overbridge task ls                                        # every task, resolved ones included
overbridge task add "<title>" [--kind <kind>] [--after <ids>]    # prints the id; kinds: impl (default), commit, ack, ci, conflict, ac
overbridge task start <id>                                # also reopens a resolved task
overbridge task resolve <id> <resolution> [--note "<why>"]
overbridge task status                                    # `left`, `blocked`, and criteria met, skipped and open
```

## Keeping it

- Run `overbridge task ls` before adding. Reuse a task that covers the work and add only what is missing: an earlier run, or an inbox event (a conflict, red CI, review comments), may have added it.
- An acceptance criterion is a `--kind ac` task titled `<item id> <letter>: <criterion>`, so the items of a stack stay apart.
- Start a task when its work begins and resolve it as soon as it ends, never in a batch at the end.
- A title or note holds no secrets.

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

A run is finished when `overbridge task status` shows an empty `left`, and `acs.open` holds only criteria resolved as `blocked`. Until then, carry on with what is listed. Name every blocked and skipped task, with its note, in the final summary.

Never resolve a task to end the turn. Waiting on a queued check or on the user still ends the turn as usual: the list stays as it is.
