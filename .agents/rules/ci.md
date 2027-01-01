---
paths:
  - "crates/ob-work/src/ci/**"
  - "crates/ob-work/src/ship/**"
  - "crates/ob-forge/src/ci.rs"
  - "crates/ob-ghcli/src/ci.rs"
  - "crates/ob-provider-github-run/src/failed_log.rs"
  - "crates/ob-forge/src/failed.rs"
  - "crates/ob-watch/src/ci.rs"
  - "crates/ob-provider-github-actions-run/**"
  - "crates/ob-ws/src/precommit.rs"
---

- Read CI logs, run ids, rerun words and default-branch status through `ob_forge::CiRuns` / `ob_watch::CiProvider`, implemented in the `ob-provider-*-run` crate; binaries inject it. The GraphQL rollup queries and their parsing stay with the forge.
- `ci rerun` reruns a failed job at most 2 times per check and commit.
- Refuse `ci wait`, `gh pr checks --watch` and `gh run watch`; nothing waits on CI.
- Keep `ship prepare` pure over the `Deps` trait. Goldens live in `tests/golden/ship/<case>.{world.json,out}`.
- The pass store (`crates/ob-checkq/src/pass.rs`) skips a repeat `overbridge check` on an identical `worktreeTree`; `--force` reruns.
- Parse command lines with the Node `parseArgs` semantics that the goldens pin.
