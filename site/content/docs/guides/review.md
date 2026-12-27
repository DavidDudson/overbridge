+++
title = "Review and feedback"
weight = 2
+++

## Approve what waits on you

- **Plan.** Approve or change the plan before the agent implements it.
- **Local review.** Where it applies, finished work waits for you before the push. Open the Local review tab (`@local-review`) and press `enter` to review chunk by chunk. The root `config.yml`'s `agent.local-review` sets where it applies; unset, your GitHub role on the repo decides.
- **Proposals.** Changes of a kind `agent.approvals` marks, code comments by default, show in the workspace's diff pane: `y` approve, `n` deny, `c` ask for a change, `e` edit.
- **Requests.** A command the guard blocks can be requested by the agent. Decide it in the Requests tab (`@requests`).

The [GUI](@/docs/guides/gui.md) has its own keys for these.

## Review requests

With `review-env.enabled: true` in the root `config.yml`, each pull request that asks you directly for review gets its own workspace. Its agent reviews and holds the findings, posting nothing. In the PRs tab, `v` reads them beside the diff, `P` picks which to post, `A` approves and `X` dismisses the request. See [review environments](@/docs/reference/manual.md#review-environments).

## Review feedback

The [watch](@/docs/concepts/watch.md) brings a workspace back when a review bot comments, a conflict appears or CI fails. To act on feedback yourself, run `/pickup` in the workspace, or give it a pull request URL or number. It resolves bot threads only.

In the PRs tab, `W` sends a watched pull request's workspace its task now and `w` pauses or resumes it.

To review someone else's pull request, run `/mob-review` with its URL or number.

## Next

[Clean up and drive day to day](@/docs/guides/daily.md).

Reference: [watch](@/docs/reference/manual.md#watch), [propose changes](@/docs/reference/manual.md#propose-changes), [requests](@/docs/reference/manual.md#requests).
