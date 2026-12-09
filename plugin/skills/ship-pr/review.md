# 5. Review panel

Required, and it runs **before the first push** of this run, so no PR is opened or updated on code the panel has not seen. Fixes pushed later for a red build (`ci.md`) or bot feedback (`/resolve-feedback`) get no second panel.

`overbridge config get review.ship-pr` prints `false` when the repo turned the step off: skip it, say so in the final summary, and go to step 6. Anything else (it prints `true` by default) means run it.

1. Run `overbridge phase mob-review`, then invoke `mob-review` (from the `overbridge-review` plugin; its plan step takes `--trigger ship-pr` from you) on the branch against its base, named explicitly: `origin/<default>`, or for a stacked layer the **local** branch of the layer below (`gh stack view` shows it; it may not be on origin yet, and a new layer has no PR for mob-review to read the base from). Skip its clean-thread prompt (Step 0): this run is unattended. It commits its small clear-cut fixes on your own branch (report-only on someone else's). Tell it **not to push**, even when the branch has a PR: step 6 pushes, after mob-review's own fix checks and, on a stack, the lower-branch checks.
   The panel includes the CodeRabbit CLI (`coderabbit-cli`, run locally on the committed diff) unless `review.coderabbit.enabled` is `false`: it can take up to `review.coderabbit.timeout-seconds` (20 minutes by default), so let it finish. When it is skipped (not installed, not signed in, rate limited), timed out or failed, the coverage table says so: put that line in the final summary, and never present it as a clean CodeRabbit review.
2. Anything it leaves at `change-requested` is a stop: fix it, or accept it with a stated reason.
3. mob-review checks and commits its own fixes. When step 4a left comments uncommitted, commit them now as their own commit. Go on to step 6; do not run the panel a second time in this run.

A stacked PR is reviewed per layer: a review of the layer below says nothing about this one. `gh stack push` pushes every layer, so before it, review every layer with commits the panel has not seen, bottom first, and run `gh stack rebase --upstack` from any layer that got fixes before reviewing the next. When this run only updates an existing PR, the panel still runs before the push, over the whole branch.
