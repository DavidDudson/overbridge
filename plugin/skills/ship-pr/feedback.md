# 11. Request Copilot and CodeRabbit

**Copilot.** The reviewer is the bot `copilot-pull-request-reviewer[bot]`; `--reviewer` does not accept it, so use the REST API:

```sh
read -r owner repo <<<"$(gh repo view --json owner,name --jq '.owner.login + " " + .name')"
pr=$(gh pr view --json number --jq '.number')
gh api -X POST "repos/$owner/$repo/pulls/$pr/requested_reviewers" -f 'reviewers[]=copilot-pull-request-reviewer[bot]'
```

A 404 or "Reviews may only be requested from collaborators" means Copilot review is not enabled for the repo: note it and carry on. An account out of Copilot premium requests gets a 201 and no review. If the PR timeline shows no `review_requested` event for `Copilot` after the request, say the quota may be spent.

**CodeRabbit, when the repo uses it.** CodeRabbit skips draft PRs on its own. The repo uses it when it has a `.coderabbit.yaml` or `.coderabbit.yml`. It also does when a `coderabbitai` comment or check shows up within about a minute of opening the PR. Ask for a review with a comment only once, and only when all of these hold:
  - The PR has no actual `coderabbitai` review yet (a "review skipped: draft" notice does not count).
  - It is a draft (CodeRabbit skips drafts).
  - Its config does not set `drafts: true` under `reviews.auto_review`.

On a ready PR it reviews on its own, and with incremental review it covers each later push, so never comment there:

```sh
gh pr comment "$pr" --body "@coderabbitai review"
```

Never ask again after a later push: no `@coderabbitai review` on follow-up pushes, whether the PR is a draft or not.

CodeRabbit is advisory and never blocks. Do not ask when the PR already shows it is out of quota or has skipped or paused the review. Signs are:
  - A comment containing `rate limited by coderabbit.ai` (it says when it is back).
  - A `CodeRabbit` check titled `Review rate limited`.
  - A skip notice, or a `failure by coderabbit.ai` comment.

A request then adds nothing and only posts another notice. Note it in the report as quota or a skip, never as a failure of the PR. A `CodeRabbit` check that is still running does not hold the PR either. It counts as absent after `review.coderabbit.pending-seconds` (5 minutes by default), so never wait for it.

Record in the report: Copilot and CodeRabbit reviews requested (or why not).

Do not wait for the reviews. The watch brings the workspace back with `/pickup` when a bot reviews or comments, and that skill resolves the threads, pushes, and stops. On a stack it keeps the chain intact: `gh stack sync`, or a manual rebase onto `origin/$BASE_BRANCH`, never the default branch.
