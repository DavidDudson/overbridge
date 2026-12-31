+++
title = "Review and feedback"
weight = 2
+++

## Approve what waits on you

- **Plan.** Approve or change the plan before the agent implements it.
- **Local review.** Where it applies, finished work waits for you before the push. Open Local review (`Alt-L`) and press `enter` to review chunk by chunk. The root `config.yml`'s `agent.local-review` sets where it applies; unset, your GitHub role on the repo decides.
- **Auto-merge.** The root `config.yml`'s `agent.auto-merge: true`, per repo, owner or everywhere, turns on GitHub auto-merge for every pull request you opened against the default branch there, once it is out of draft and nothing is stacked on it, with the watch on. The repo must allow auto-merge in its GitHub settings, or the automation log says it does not. A pull request you turned auto-merge off on stays off, and one that could already merge is left to you or [automerge](https://github.com/DavidDudson/overbridge/blob/main/docs/manual.md#automerge).
- **Ready or draft.** The root `config.yml`'s `agent.pr-open` sets how a pull request opens: `draft` (the default), `ready`, or `ready-on-green`. The last opens a draft with `<!-- ready-on-green -->` in its body, which the server marks ready once its checks pass, with the watch on. It leaves a pull request with no checks, without that line, or one you turned back to draft, alone. To hold one as a draft, delete the line.
- **Proposals.** Changes of a kind `agent.approvals` marks, code comments by default, show in Proposals (`Alt-P`): `a` approve, `d` deny, `c` ask for a change, `e` edit; `y` confirms.
- **Requests.** A command the guard blocks can be requested by the agent. Decide it in Requests (`Alt-R`).

## Review requests

Reviews (`F3`) lists the pull requests that ask for your review.

## Review feedback

The [watch](@/docs/concepts/watch.md) brings a workspace back when a review bot comments, a conflict appears or CI fails. To act on feedback yourself, run `/pickup` in the workspace, or give it a pull request URL or number. It resolves bot threads only.

In the More menu, **Wake the workspace** sends a watched pull request's workspace its task now and **Pause watch** / **Resume watch** pauses or resumes it.

To review someone else's pull request, run `/mob-review` with its URL or number.

## Findings are decided before shipping

Every review finding ends actioned, with a note of how it was fixed, or dismissed with a reason. From the next major release (`OVERBRIDGE_NEXT=1` turns it on now), `overbridge gh pr create`, `ready` and `merge`, the window's PR actions, auto-merge, ready-on-green and `gh stack submit` refuse a branch with an undecided finding and list each one. See the [upgrade guide](@/migrations/findings-decided.md).

{{<demo name="cli-findings-decided" />}}

{{<demo name="cli-findings-gate" />}}

## Next

[Clean up and drive day to day](@/docs/guides/daily.md).

Reference: [watch](@/docs/reference/manual.md#watch), [propose changes](@/docs/reference/manual.md#propose-changes), [requests](@/docs/reference/manual.md#requests).
