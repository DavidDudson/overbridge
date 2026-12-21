---
paths:
  - "crates/ob-work/src/ci/**"
  - "crates/ob-work/src/ship/**"
  - "crates/ob-ws/src/precommit.rs"
  - "src/ci-checks.ts"
  - "src/watch-turn.ts"
  - "knip.json"
---

- `ci rerun` reruns a failed job at most 2 times per check and commit.
- Refuse `ci wait`, `gh pr checks --watch` and `gh run watch`; nothing waits on CI.
- Keep `ship prepare` pure over the `Deps` trait. Goldens live in `tests/golden/ship/<case>.{world.json,out}`.
- The pass store (`crates/ob-checkq/src/pass.rs`) skips a repeat `overbridge check` on an identical `worktreeTree`; `--force` reruns.
- Parse command lines with the Node `parseArgs` semantics that the goldens pin.

- Delete a dead export or file instead of adding it to `ignoreIssues`; the baseline only shrinks.
- Entries are `cli.ts`, workers, `*-run.ts`, `*-cmd.ts`, tests and tools. Name a new entry point so one of those patterns matches.
