# 10. Wait for a green build

The PR isn't done until CI passes. The push already happened, so CI is running.

**Single PR: the watch in step 11 does this step.** Go to step 11, request the bot reviews and start `/steward` there. Everything below is the manual loop, for stacks, splits and sessions where no watch can start (listed in step 11).

Poll CI only with `overbridge pr-checks`, one call about every 30s; never with a `for`/`while`/`sleep` shell loop over `gh pr`, `gh api` or `gh run`, nor a `gh pr view` loop.

1. **Watch the checks, but not the human-approval gates.** A check that waits for a person (a policy or approval bot, a visual-review check) stays `pending` until someone acts. Identify such checks once, by name, tell the user which you are treating as gates, and poll a filtered view:
   ```sh
   GATES='policy-bot'     # regex of gate names for this repo, case-insensitive; extend it as you learn them
   overbridge pr-checks <repo> --pr <pr> \
     | jq --arg g "$GATES" '[.[] | select((.name | ascii_downcase | test($g)) | not)]
           | {unfinished: (map(select(.bucket=="pending")) | map(.name)),
              failed:     (map(select(.bucket=="fail"))    | map(.name))}'
   ```
   `overbridge pr-checks` prints what `gh pr checks --json name,state,bucket,link` prints (`bucket` is one of pass, fail, pending, skipping, cancel). For the PR this workspace claims, while its branch is checked out, it reads the overbridge server's shared PR read, so polling costs no GitHub call of its own, and it adds a pending row until GitHub has your local HEAD. Any other PR, or HEAD on another stack layer, is read from GitHub directly. The claim moves between stack layers only when `overbridge pr <repo>` runs, so run it after `gh stack up` or `down`. `<repo>` is the repo name `overbridge status` shows; always pass `--pr`. Use `gh pr checks` only when `overbridge pr-checks` fails.
   Re-poll until `unfinished` is empty, then **return**: a still-pending gate does not block moving on. Hand the user the link of a pending gate (the `link` field of its row) and say it needs their approval, not a rerun.
2. **If a check fails**, read why: `gh run view <run-id> --log-failed`.
3. **Classify each failure:**
   - **Caused by this branch** (merge conflict, type error, test failure from your change): fix it. For a branch behind its base, use the `merge-main` skill on a normal PR; on a stack use `gh stack sync`, never a plain rebase of one mid-stack branch. Commit, push, re-watch.
   - **Suspected flake** (infra timeout, network blip, known-intermittent test, passes on re-run, or an outage in a setup step such as a 5xx downloading a tool or action): rerun only the failed job, **up to 2 times** per job: `gh run rerun <run-id> --failed` or `gh run rerun --job <job-id>`. Track a per-job count. After two reruns that still fail, treat it as real and surface it rather than looping.
   - **Unrelated** (pre-existing breakage on the base, an outage affecting every PR): surface it to the user, don't chase it.
4. Re-watch after every fix or rerun, and after every later push to the PR (review fixes, a merge of main, a rebase). Loop until every non-gate check is green, a failure is confirmed real and unfixable, or the rerun budget is spent.
5. **Never declare the build green without confirming on GitHub that the checks passed.** Never rerun an approval gate hoping it turns green.
