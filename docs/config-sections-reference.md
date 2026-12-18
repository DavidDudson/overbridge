# Config sections reference

Generated from the section structs by `OB_CONFIG_BLESS=1 cargo test -p ob`; do not edit. See [decisions/config-per-crate.md](decisions/config-per-crate.md).

## checkq

Check queue tunables beyond the `check-queue:` block.

Reload: restart. Set from: the root config.yml and a repo's overbridge.yml.

| key | type | default | description |
|---|---|---|---|
| `checkq.cache.kept-passes` | integer | `500` | Passes kept per store; the oldest are dropped past this. |
| `checkq.cache.failure-max-age` | string (such as 30s) | `"10m"` | How long a failure is replayed instead of rerun. |
| `checkq.cache.test-failure-max-age` | string (such as 30s) | `"2m"` | How long a failed test run is replayed (shorter: tests are more often flaky). |
| `checkq.cache.network-failure-patterns` | array | `["ECONNREFUSED","ECONNRESET","ETIMEDOUT","ENOTFOUND","EAI_AGAIN","ENETUNREACH","EHOSTUNREACH","ERR_SOCKET_TIMEOUT","socket hang up","FetchError","getaddrinfo","could not resolve host","network is unreachable","connection (?:refused\|reset\|timed out)","TLS handshake timeout"]` | Output fragments (matched without regard to case) that mark a failure as environmental, so it is never replayed. |
| `checkq.output.tail-lines` | integer | `40` | Lines of a failed run's tail shown and stored. |
| `checkq.output.tail-chars` | integer | `4000` | Characters of that tail, at most. |
| `checkq.output.keep-size` | string (such as 64MiB) | `"4000000B"` | Bytes of a captured run kept for `--capture`. |
| `checkq.history.kept-runs` | integer | `20` | Run times kept per repo and exact command. |
| `checkq.queue.load-settle` | string (such as 30s) | `"1m"` | How long the 1-minute load average takes to show a new run. |
| `checkq.queue.skip-min-runs` | integer | `3` | Passing runs of the exact command a queue skip needs. |
| `checkq.agent-call.limit` | string (such as 30s) | `"10m"` | The longest one tool call may run. |
| `checkq.agent-call.margin` | string (such as 30s) | `"30s"` | Slack left so a check gives up before the call is cut. |
| `checkq.kill-wait` | string (such as 30s) | `"2s"` | How long to wait for a killed run to exit. |
| `checkq.scope.test-targets` | array | `["test","test:unit"]` | Package script or target names that run a whole test suite. |
| `checkq.scope.test-runners` | array | `["vitest","jest"]` | Test runner programs that must be given spec files or a changed-only flag. |
| `checkq.scope.max-specs` | integer | `5` | Spec files named before the list is called too wide to be a scope. |
