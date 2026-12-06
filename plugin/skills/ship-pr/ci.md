# 10. Wait for a green build (only where waiting is allowed)

The push already happened, so CI is running.

**Single PR: the watch does this step.** Go to the watch hand-off in step 10-11 and stop after the bot review requests. A workspace never waits on CI while the watch can take its PR: the guard refuses `overbridge ci wait`, `gh pr checks --watch` and `gh run watch`. Push, check the PR is open and everything is pushed, then stop; the watch brings the workspace back when CI fails. Waiting is allowed only in a run the watch started (its task says `overbridge watch:`) or when the watch will not take the PR (a stack, a split, `watch` false in step 1).

Where waiting is allowed, wait with `overbridge ci wait`; never poll with a `for`/`while`/`sleep` shell loop over `gh pr`, `gh api` or `gh run`, nor a `gh pr view` loop (the guard refuses them).

```sh
overbridge ci wait <repo> --pr <pr>
```

`<repo>` is the name `overbridge status` shows; always pass `--pr`. It blocks until every non-gate check has finished, and prints `{green, failed:[{name,class,logTail,link,reruns}], gates:[{name,bucket,link}], rerun, unfinished, timedOut, noChecks}`. Exit 0 green, 1 not green, 124 timed out (`--timeout`, default 45 minutes). Run `overbridge pr <repo>` after `gh stack up` or `down`, so the claim follows the layer.

- **Gates** are checks that wait for a person (a policy or approval bot, a visual-review check). `ci.gates` in the root `config.yml` lists them as regexes; `--gates <regex>` replaces that list for one call. Identify new ones by name, tell the user which you are treating as gates and tell the user to add them to `ci.gates`. A pending gate does not block: hand the user its `link` and say it needs their approval, not a rerun.
- **Flakes are handled for you.** A failure whose log looks like infrastructure (a timeout, a 5xx downloading a tool, a lost runner) is rerun up to 2 times per check per commit, and then reported. `--no-rerun` turns that off.

For each entry in `failed`, by `class`:

- **`fail`** (the log tail shows a merge conflict, type error or test failure from your change): fix it. For a branch behind its base, use the `merge-main` skill on a normal PR; on a stack use `gh stack sync`, never a plain rebase of one mid-stack branch. Commit, push, wait again. Read the failing step from `overbridge pr context` (each failing check with its log tail, from the cached bundle; `--fresh` when its `head` is not your `git rev-parse HEAD` or the check finished after it was read), then `overbridge ci logs <repo> --pr <pr>` for more (trimmed, cached; `--tail <n>` for more lines, `--run <id>` for one run), never `gh run view --log-failed`.
- **`infra`** (it already had its reruns, `reruns: 2`): treat it as real and surface it rather than looping.
- **`cancel`** (a person or a newer push stopped the run): check the head SHA is current, then rerun it once with `overbridge ci rerun <repo> --pr <pr> --check <name>`; if it stays cancelled, surface it.
- **Unrelated** (pre-existing breakage on the base, an outage affecting every PR): surface it to the user, don't chase it.
- A failure the tail does not call `infra` that you judge a flake (passes on re-run): `overbridge ci rerun <repo> --pr <pr> --check <name>`, which shares the same budget of 2 and refuses after that.

Wait again after every fix and after every later push to the PR (review fixes, a merge of main, a rebase). Stop when `green` is true, a failure is confirmed real and unfixable, or the rerun budget is spent. `noChecks` means GitHub reported no checks at all: say so, never call it green. **Never declare the build green without `green: true` from `ci wait`** (when you could not wait, say the build is left to the watch), and never rerun an approval gate hoping it turns green.
