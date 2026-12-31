---
name: audit-ci
description: 'Audit recorded CI runs and report a ranked plan to make CI faster, cheaper and less often red. Use for "audit CI", "why is CI slow".'
disable-model-invocation: true
---

# Audit CI

Turn recorded runs into a ranked plan:

```
collect runs → compute numbers → explain failures → find work a PR does not need → ranked report
```

Report only: edit nothing, file nothing, rerun nothing.

## Arguments

Free text, all optional: a repo (`owner/name`, default: this worktree's), a workflow, a number of runs (default 100), or a focus (`speed`, `cost`, `failures`).

## 1. Collect

When the repo is this worktree's, first run `mcp__overbridge__providers_ls {}`. If `github-actions` is not active, say this skill audits GitHub Actions runs only, and stop.

Put every file in the scratchpad. Sample finished pull request runs:

```sh
overbridge gh api 'repos/<owner>/<repo>/actions/runs?event=pull_request&status=completed&per_page=100' --jq '[.workflow_runs[] | {databaseId: .id, workflowName: .name, headBranch: .head_branch, headSha: .head_sha, conclusion, createdAt: .created_at}]' > <scratch>/runs.json
jq -r '.[].databaseId' <scratch>/runs.json | xargs -I RUN overbridge gh api --paginate "repos/<owner>/<repo>/actions/runs/RUN/jobs?filter=all&per_page=100" --jq '.jobs[]' > <scratch>/jobs.jsonl
```

Add `--workflow <name>` for one workflow. This costs one API call per run; on a rate limit, stop and report the smaller sample.

## 2. Compute

`ci-stats.jq` is beside this file:

```sh
jq -n --slurpfile runs <scratch>/runs.json --slurpfile jobs <scratch>/jobs.jsonl -f <skill folder>/ci-stats.jq > <scratch>/stats.json
```

When a workflow has gate jobs (they only report other jobs' results), add `--arg gates '<regex of their names>'`. Without it a gate fails beside every real failure and no job is ever `sole`.

All times are minutes. Take every number in the report from this file.

- `wall` and `critical_path` cover first attempts in which every job passed. `wall` includes queueing; `critical_path` is execution only.
- The critical path is read from job timestamps. Check it against the workflow's `needs` graph before recommending a change to it.
- `billed_minutes` rounds each job up to a minute, 0 on self-hosted. The per-minute rate differs by runner: do not compare billed minutes across operating systems as money. A public repo pays nothing for standard runners: say which applies.
- `red_rate` is failed runs over passed and failed runs, on each run's latest attempt. Cancelled runs are left out.
- `per_pr` groups runs by head branch, within the sample only. Forks that share a branch name count as one.
- A `queue` p50 that is large next to `run` means runner concurrency, so fewer jobs beat faster jobs.

## 3. Explain failures

For the top ten `failures` rows, read one or two examples with `mcp__overbridge__ci_logs {"repo": "<repo>", "job": "<id>"}`. For a repo this workspace does not hold, use `overbridge gh api repos/<owner>/<repo>/actions/jobs/<id>/logs`. Group rows by cause, not by job, and give each cause:

| Cause | Catch it locally with |
| --- | --- |
| format, lint, types | a pre-commit or pre-push hook, or the repo's `check` command |
| test of changed code | an affected-only test run before the push |
| stale generated file | a regenerate-and-compare step in the same hook |
| conflict with the base | syncing the base before the push |
| flaky (`flaky` above 0, or the same test passes on rerun) | fixing or quarantining the test; no local check helps |
| infrastructure | a retry or cache fix in the workflow |

Say when the local command already exists and was evidently not run.

## 4. Find work a PR does not need

Read the workflow files and the slowest jobs' definitions from the default branch (`git show origin/<default>:<path>`, or `overbridge gh api` for another repo). Look for:

- jobs that run whatever the diff touches: path filters, affected-only targets
- packaging, release or full-platform builds that could run on the default branch or nightly. A job that is never `sole` in `failures` caught nothing on its own in the sample.
- the same code compiled by several jobs; missing or thrashing caches
- superseded runs not cancelled (`concurrency`), against `cancelled_minutes`
- jobs so short that queueing and setup dominate: merge them
- scanners and scheduled workflows that take runners from PRs

## 5. Report

Lead with the sample (runs, dates) and the headline: wall clock p50 and p90, critical path, billed minutes per PR, red rate. Then one plan, ranked by saving over cost:

| # | Change | Saves (wall / runner minutes / failures) | Cost and risk | Evidence |
| --- | --- | --- | --- | --- |

Every row carries a number from the sample and links a run, job or workflow line. Mark an estimated saving as an estimate. Under the table, give what was not measured and why.
