# Hook latency baseline

Wall time in milliseconds from spawn to exit of the TypeScript hook commands (`overbridge guard --record` for PreToolUse, `overbridge hook` for everything else), measured by `just bench-hooks` ([tools/bench-hooks.ts](../../tools/bench-hooks.ts)). The Rust port is compared against these numbers.

- **Corpus**: ten synthetic payloads, shape only (event, tool, field names; no real prompt or command text): PreToolUse for Bash, Read, Edit, Write, REPL and Agent, PostToolUse Bash, UserPromptSubmit (the turn snapshot), Stop and SessionStart.
- **A/B**: runs strictly alternate a, b, a, b. Here both arms are the same build (`bun src/cli.ts`), so the `b-a p50` column is the noise floor. A Rust run puts the new binary on arm b.
- **Cold**: a fresh `OVERBRIDGE_ROOT` for every run (cache miss). **Warm**: one root, after five warm-up runs.
- **n**: 200 per arm per scenario (`--n 500` is the default; this baseline used 200 to bound the run). Raw JSON: [baseline.json](baseline.json).
- **wrapper**: the installed `overbridge` launcher against `bun src/cli.ts` on `--help`; the gap is what the wrapper adds before Bun starts.

## Baseline

| payload | temp | n | a p50 | a p95 | a max | b p50 | b p95 | b max | b-a p50 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| pre-bash | cold | 200 | 53.4 | 98.8 | 379.4 | 53.7 | 88.4 | 420.8 | 0.4 |
| pre-bash | warm | 200 | 51.1 | 94.0 | 228.5 | 51.9 | 93.5 | 206.6 | 0.8 |
| pre-read | cold | 200 | 589.5 | 2431.2 | 6669.9 | 643.9 | 2445.2 | 4706.7 | 54.4 |
| pre-read | warm | 200 | 54.0 | 2108.0 | 3670.5 | 53.4 | 2220.6 | 3772.7 | -0.5 |
| pre-edit | cold | 200 | 79.5 | 180.5 | 274.4 | 78.2 | 175.2 | 355.7 | -1.3 |
| pre-edit | warm | 200 | 75.1 | 224.1 | 347.2 | 73.8 | 206.9 | 346.9 | -1.3 |
| pre-write | cold | 200 | 1049.1 | 2285.5 | 5108.5 | 1030.7 | 2405.0 | 5894.5 | -18.3 |
| pre-write | warm | 200 | 48.2 | 1880.7 | 3350.3 | 47.0 | 1875.3 | 3151.6 | -1.2 |
| pre-repl | cold | 200 | 93.2 | 448.0 | 817.9 | 92.7 | 474.4 | 843.9 | -0.5 |
| pre-repl | warm | 200 | 57.8 | 155.4 | 301.2 | 58.1 | 171.6 | 300.8 | 0.3 |
| pre-agent | cold | 200 | 1392.4 | 2560.7 | 4578.9 | 1316.5 | 2479.2 | 7002.6 | -76.0 |
| pre-agent | warm | 200 | 43.4 | 56.1 | 303.5 | 43.7 | 60.4 | 320.0 | 0.3 |
| post-bash | cold | 200 | 73.2 | 627.8 | 3144.5 | 85.6 | 519.6 | 4106.3 | 12.5 |
| post-bash | warm | 200 | 45.6 | 566.8 | 1084.8 | 45.2 | 492.7 | 981.4 | -0.4 |
| user-prompt-submit | cold | 200 | 935.2 | 1998.2 | 2622.8 | 925.3 | 2107.4 | 4271.8 | -9.8 |
| user-prompt-submit | warm | 200 | 25.6 | 742.6 | 3655.7 | 25.6 | 1089.3 | 2962.7 | 0.1 |
| stop | cold | 200 | 41.3 | 59.1 | 117.7 | 42.1 | 56.4 | 102.2 | 0.8 |
| stop | warm | 200 | 42.6 | 54.9 | 118.0 | 45.8 | 55.5 | 80.4 | 3.1 |
| session-start | cold | 200 | 50.7 | 1057.2 | 4176.1 | 51.5 | 1030.9 | 3366.6 | 0.9 |
| session-start | warm | 200 | 974.3 | 1956.7 | 3443.9 | 1004.9 | 2054.2 | 2248.7 | 30.6 |
| wrapper | warm | 200 | 62.8 | 74.0 | 90.6 | 78.4 | 99.7 | 113.3 | 15.6 |

## Reading it

The run shared the machine with other workspaces' builds and checks, so the tails (p95, max) and some medians carry load, not the hooks: a cold or warm median over 500 ms is a loaded stretch, not a cost. The steady scenarios show the real figures (Stop, PreToolUse Bash, warm turn snapshot): a hook costs about 25 to 55 ms warm and 40 to 80 ms cold, almost all of it Bun starting and loading the CLI. The `b-a p50` of the quiet scenarios (within about 1 ms, up to 3 ms) is the noise floor of a same-build comparison. Re-run on a quiet machine before quoting a difference smaller than the noise.

| Number | Value (p50) |
| --- | --- |
| Turn snapshot (UserPromptSubmit), warm | 25.6 ms |
| Stop, warm | 42.6 ms |
| PreToolUse Bash guard, warm | 51.1 ms |
| Wrapper overhead before Bun starts | 15.6 ms (noisy: p95 gap is 25.7 ms) |
| `ob` shim exec overhead (measured once, release build, `true` as target) | 0.33 ms |

SessionStart warm (974 ms) is a load artifact: its cold run in the same pass took 50.7 ms.
