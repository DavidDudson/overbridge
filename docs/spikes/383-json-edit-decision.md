# Decision: is `overbridge json edit|check` needed?

Issue: [#383](https://github.com/DavidDudson/overbridge/issues/383), part of [#375](https://github.com/DavidDudson/overbridge/issues/375).

## Recommendation

**Defer. Do not build `json edit` or `json check` yet; decide again once a week of script profiles exists.**

The question is whether `python3` calls are JSON rewrite scripts (worth `json edit`) or something else. The data to answer it
is the interpreter script profile that [#385](https://github.com/DavidDudson/overbridge/pull/385) records on each Bash call
(interpreter, imports, file reads and writes, JSON use). That landed on 2026-12-06, so history holds almost no profile yet (4 of the 178 calls
below, all `bun`; every `python3` call is "unprofiled"). Building a rewrite tool from run times alone would be a guess.

## What the data says today

`overbridge history --by scripts` (added here) over the last 7 days:

| interpreter | calls | workspaces | failed | p50 | p95 | profiled |
| ----------- | ----: | ---------: | -----: | --: | --: | -------: |
| python3     |    92 |          9 |     21 |  4.1 s | 29 s | 0 |
| bun         |    82 |         20 |      5 |  0.3 s | 3.5 s | 4 |
| perl        |     2 |          1 |      0 | 1.7 s | 1.7 s | 0 |
| node        |     2 |          2 |      1 | 0.1 s | 0.1 s | 0 |

The same run over all history gives 2,079 `python3` calls in 146 workspaces (246 failed, p50 0.55 s, p95 25 s), still with no
profile. Two facts hold either way: `python3` fails far more often than `jq` (about 23% against 4%, from `overbridge history --by patterns --hours 168`), and its run times are
bimodal, which fits the issue's guess without confirming it.

## Rule for the next look

Run `overbridge history --by scripts --hours 168` after a full week of profiled calls. Build when **both** hold:

- at least 10 JSON-rewriting calls a week (the `rewrite` column: JSON handled and files written), and
- those calls come from at least 2 workspaces.

Otherwise do not build; read-only JSON use is already served by `jq`. If the rule says build, scope is as in the issue: `json edit <glob>
--set path=value --del path --map expr` (key order kept, `--dry-run`, atomic write, summary of files read, changed and unchanged with a
sample diff) and `json check <glob> [--schema file]`, with tests, native-tools rows and guard allow-list entries.

## Shipped with this decision

- `overbridge history --by scripts`, the view the rule reads.
- Revisit date: after 2026-12-13.
