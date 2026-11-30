# 11. Request Copilot and CodeRabbit, wait, then resolve feedback

**Copilot.** The reviewer is the bot `copilot-pull-request-reviewer[bot]`; `--reviewer` does not accept it, so use the REST API:

```sh
read -r owner repo <<<"$(gh repo view --json owner,name --jq '.owner.login + " " + .name')"
pr=$(gh pr view --json number --jq '.number')
gh api -X POST "repos/$owner/$repo/pulls/$pr/requested_reviewers" -f 'reviewers[]=copilot-pull-request-reviewer[bot]'
```

A 404 or "Reviews may only be requested from collaborators" means Copilot review is not enabled for the repo: note it and carry on. An account out of Copilot premium requests gets a 201 and no review: if the PR timeline shows no `review_requested` event for `Copilot` after the request, say the quota may be spent and skip the wait below.

**CodeRabbit, when the repo uses it.** CodeRabbit skips draft PRs on its own. The repo uses it when it has a `.coderabbit.yaml` or `.coderabbit.yml`, or a `coderabbitai` comment or check shows up on the PR within about a minute of opening it. Ask for a review with a comment only once, and only when none exists yet: the PR has no actual `coderabbitai` review yet (a "review skipped: draft" notice does not count), and it is a draft (CodeRabbit skips drafts) whose config does not set `drafts: true` under `reviews.auto_review`. On a ready PR it reviews on its own, and with incremental review it covers each later push, so never comment there:

```sh
gh pr comment "$pr" --body "@coderabbitai review"
```

Never ask again after a later push: no `@coderabbitai review` on follow-up pushes, whether the PR is a draft or not. If CodeRabbit answers that it is rate limited (a comment containing `rate limited by coderabbit.ai`, which says when it is back), note it and skip its wait below; that is quota, not a failure.

Record in the report: Copilot and CodeRabbit reviews requested (or why not).

On a single PR, start Claude Code's `/steward <pr>` now, as a user command typed at the prompt (a built-in, not a skill). It is the watch half of `/ship` ([docs](https://code.claude.com/docs/en/ship-command)): it fixes failing checks, reruns failed ones, merges the base branch into the branch, answers review comments, resolves threads and re-requests reviews, and says so in the session when checks pass and comments are answered. Never run `/ship` here: it would commit and review again, duplicating step 5, and it cannot make a draft, use `TEMPLATE.md` or set a base. The watch pushes to the checked-out branch, so stay on it. Then:

1. Check it started: `/tasks` lists a scheduled task whose name starts with `/steward --tend`. Tell the user it runs for up to 7 days or until the PR merges, and that `/ship stop` ends it. If it did not start, use the manual loop below.
2. Wait up to 15 minutes for its "checks pass and comments answered" report. Stop early when only a human-approval gate or an unavailable or out-of-quota reviewer is outstanding. Step 12 does not wait for the watch to finish: say in the summary that it is still running.
3. Run the filtered poll from step 10 item 1 once to confirm on GitHub that the non-gate checks passed, and hand the user the link of any pending gate. Then do step 12 and skip the numbered loop below.

Use the manual loop instead when: the PR is on a stack or a split (a watch follows one checked-out branch and a second watch ends the first), `/steward` is missing or refused (Claude Code below v2.1.330, `CLAUDE_CODE_DISABLE_SHIP=1`, `gh` below 2.63, git below 2.38), the session is in `bypassPermissions`, plan mode or a background session (no watch starts), or the PR is on a fork or not on github.com.

1. Poll until each reviewer's review lands, every ~20 to 30s, one call per poll. Copilot usually takes a few minutes, CodeRabbit up to about ten:
   ```sh
   gh api "repos/$owner/$repo/pulls/$pr/reviews" \
     --jq '.[] | select(.user.login | test("copilot|coderabbit"; "i")) | {who: .user.login, state, at: .submitted_at}'
   overbridge pr-checks <repo> --pr "$pr" | jq '.[] | select(.name | test("coderabbit"; "i"))'
   ```
   A reviewer is done when it has a review newer than the last push, or (CodeRabbit) its `CodeRabbit` check has finished. Skip a reviewer that is not enabled, unavailable or out of quota, or when nothing appears after a reasonable wait: say so and move on.
2. Invoke the `resolve-feedback` skill on the PR. It treats Copilot and CodeRabbit alike. On a stack it must keep the chain intact: `gh stack sync`, or a manual rebase onto `origin/$BASE_BRANCH`, never the default branch.
3. **Go round again.** Pushed fixes can raise new bot comments. Do not re-request CodeRabbit; wait for whatever review its incremental mode starts, or move on if none comes. Repeat steps 1 and 2 until no bot thread is left unresolved and no review is in flight, at most three rounds; then report what is left.
4. When it finishes, confirm the build is still green (step 10's rules) before reporting done.
