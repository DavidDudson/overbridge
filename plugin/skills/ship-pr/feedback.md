# 11. Request Copilot and CodeRabbit

```text
mcp__overbridge__pr_request_reviews {"repo": "<repo>", "pr": "<n>"}  # pr, repo optional
```

It asks Copilot once, and comments for a CodeRabbit review once, only on a draft CodeRabbit has not answered. For each it returns `requested` and `why`. Record both in the report. A quota, skip or pause is never a failure of the PR.

Never ask again after a later push. CodeRabbit is advisory and never blocks, so never wait for it. One exception to asking once: when `coderabbit.why` says the repo shows no CodeRabbit config, comment or check, run the command once more at the end of step 12.

Do not wait for the reviews. The watch brings the workspace back with `/pickup` when a bot reviews or comments, and that skill resolves the threads, pushes, and stops. On a stack it keeps the chain intact: `gh stack sync`, or a manual rebase onto `origin/$BASE_BRANCH`, never the default branch.
