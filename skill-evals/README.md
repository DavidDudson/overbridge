# Skill evals

Fixed briefs that compare one skill before and after a change. Nothing here runs in CI or in a session: it spends
model tokens, so run it by hand.

```sh
cargo xtask skill-eval plugin/writing                 # working tree against the merge base with origin/main
cargo xtask skill-eval plugin/writing --base HEAD~1 --runs 3
```

Flags: `--base <ref>`, `--runs N` (per brief and arm, default 1), `--model` and `--judge-model` (default `sonnet`),
`--max-cost-usd` (per arm, default 5).

Each arm runs through `claude plugin eval` with only the plugin loaded. Only the skill under test differs between
them. The judge sees the brief and two responses, never the arm, and judges every pair in both orders. A pair is a
win or a loss only when both orders pick the same arm; anything else is a tie.

One run per brief is noisy: the same comparison can reverse between invocations. Decide on `--runs 5` or more, with
the models you care about. The controls test the judge, not the sample size.

Two controls run on one response. Identical copies must have no winner, and the response must beat its own opening
third. The command exits 1 when a control fails or a pair could not be judged: do not trust those counts.

## Add a skill

Add `skill-evals/<plugin>/<skill>/<brief>.md`, one brief per file. An optional `judge.md` beside them replaces the
judge's question. The runs have read-only tools and no MCP servers, so a brief must carry its own material and ask
for a text answer.
