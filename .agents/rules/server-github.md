---
paths:
  - "crates/obd/src/{prlist,pr,worklist,webhook,gh,top}_*.rs"
  - "crates/obd/src/{automerge,landed,webhook,upstream}.rs"
  - "crates/obd/tests/**"
  - "crates/ob-provider-github-run/src/**"
  - "proto/fixtures/webhook/**"
---

- Keep `tests/prlist_points.rs` green: it pins the GitHub points of a simulated four hours (`crates/ob-provider-github-run/tests/fixtures/prlist-day.json`). A change in the calls fails it until `expected` is updated on purpose. REST costs no points.
- Keep the GraphQL `query_cost` model identical in `ob-provider-github-run` and the test.
- Send `gh` mentions, PR list and item reads through the shared client and rate gate. A rate-limit failure feeds the gate; a paused gate serves cache and runs no unforced read.
- Refresh `top:<ws>` with `force=1` (`landed.rs`) when a fresh @prs read no longer holds a workspace's PR open or a gh write names the workspace (at most once per 5 s). `watch.landed-refresh: false` turns it off. Never add a poll for it.
- Keep CI job recording (`ci_jobs.rs`) to claimed branches of non-review workspaces, read by `ETag` REST through the shared gate, at most 30 requests a pass. Count a run only while its branch was owned.
- Keep the merge decision pure in `automerge.rs`: only a claimed or watched PR, and only through `prs act automerge`, which re-checks it live and never walks a stack. Under `agent.auto-merge`, arm any PR you authored, claimed or not, only through `prs act arm`: it enables GitHub auto-merge with the mutation that cannot merge, never `gh pr merge --auto`. Mark a draft ready only under `agent.pr-open: ready-on-green`, through `prs act ready-green`, which readies only a PR whose body carries `<!-- ready-on-green -->` and leaves one whose draft state was ever changed. From the next major, turn auto-merge off only through `prs act disarm`, on a claimed, watched, opted-in or set-aside PR.
- Read a top refresh's PRs from `/pr-checks?prs=` (one call a repo) and its work item from `/gh/read`, with `gh` only when no server answers or the batch cut a PR short; a 502 keeps the old rows. Drop a repo's batch on `/gh/invalidate`.
- Do not make `obd` depend on `ob-provider-github-run`'s HTTP client from `webhook` code. The webhook relevance check reads the held @prs list.
- Keep GitHub's signature check and payload parsing in `ob-provider-github-run` `webhook.rs`, free of its HTTP client; `obd` keeps the answers.
- Verify webhook signatures with HMAC-SHA256 in constant time. Keep the answer order of `decide`: 404, 405, 413, secret 503, signature 401, headers 400, duplicate 200, ping, ignored, JSON 400, hint, 500.
- Never gate a handle in `prlist_run::install` on the upstream: obd runs with none, and a handle behind it is a duty that never runs. Install a duty that needs no `gh` token (sweep, keep, wake) before the `gh` gate, with a case in the `install` test.
