---
paths:
  - "crates/ob-history/**"
  - "crates/ob-history-native/**"
  - "crates/ob-turn/**"
  - "proto/fixtures/turn/**"
  - "src/history*.ts"
  - "src/nx-output.ts"
  - "crates/ob-history/src/export/**"
  - "crates/ob-shellview/src/bash_pattern.rs"
  - "docs/stats-export.md"
  - "src/human-*.ts"
  - "src/usage-*.ts"
  - "src/history.ts"
  - "src/limits.ts"
---

- Keep `ob-history` free of `ob-config`. `ob-history-native` (layer 1) reads config, state and the local UTC offset and calls `ob-history`; the `ob` shim and `ob-mcp` call `serve_cli`.
- Deny `as_conversions` and `wildcard_enum_match_arm` in `ob-history`. Cast through the checked helpers in `num.rs`. Print numbers the way JavaScript does.
- Keep output byte-identical to the goldens in `crates/ob-history/tests/golden` (`views`, `edge`, `rec`, `idle`, `perf`, `claimed`, `export`). Change a golden only with a deliberate output change, by hand or re-recorded from `ob history`; never edit output to fit a golden.
- Add a view as a module beside `hooks.rs`, a `views.rs` arm and a golden case. A view that `run` does not fold returns `Ran::NotPorted` (exit 3).
- Make `serve_cli` always answer `Served { code, out, err }`. Print usage errors, unknown flags and unreadable files as `overbridge: <message>` on stderr with exit 1.
- Keep `links.rs` free of `gh` lookups outside the online export. Bound every `gh` call (`run_gh`, 30 s). A failing `gh` keeps the snapshot's earlier value.
- Write `export` and `perf.json` by tmp and rename, mode 0600 (folder 0700). `ob-history perf` takes its prices, links, working hours and claims from the `--deps` file; keep `tests/perf_golden.rs` green.
- Keep `tests/native_golden.rs` replaying every `ob-history` golden through `serve_with`.

- Build the worktree tree object through a throwaway `GIT_INDEX_FILE`; never touch the repo's own index. Put every git call under a 10 s limit and the repos under a 15 s budget.
- `Seed::Index` copies the worktree index and must fall back to `Seed::Head` when the copy or `add -A` fails, or when the index holds an assume-unchanged, skip-worktree or fsmonitor-valid entry. Both seeds must write the same tree; keep the test that asserts it.
- Keep the ring file, diff cache (same sha1 file names and `focused_diff_args`), usage and context parsers readable by the TypeScript side: both sides read each other's files.
- Keep `prompt_title` cutting on UTF-16 units and dropping a surrogate pair the cut would split.
- Keep `proto/fixtures/turn/corpus.json` the source of truth, edited by hand; `crates/ob-turn/tests/corpus.rs` replays every case. `tests/snapshot.rs` runs against real repositories.
- Skip snapshots when `OVERBRIDGE_NO_TURN_SNAPSHOT` is set (`Options::from_env`).

- Never store prompt text, Bash text or secrets in history. Store tool names and a command class. Only `overbridge check` records keep a command line, redacted by `crates/ob-shellview/src/redact.rs`.
- Keep `history.ts` importing node builtins, `paths.ts` and `json.ts` only, as the hook loads it. Keep `nx-output.ts` hook-light too.
- Put a new history field in `ClaudeRecord` and the hook's enrichment.
- Keep `bash_pattern.rs` storing the shape of a call, never its words.
- Keep `docs/stats-export.md` and its sample in step with `DenialRecord` and the export lines.
- Add a Tickets sort key to `Keyset.worklist` so the legend, help panel and bindings clash check follow.

- Never store prompt text, Bash text or secrets in history, `perf.json` or the export. Human input wording lives only in `<meta>/human-input/<ws>.jsonl` (0600), redacted and size-capped; `OVERBRIDGE_NO_HUMAN_TEXT` stores none.
- Keep `src/human-stats.ts` and `src/usage-series.ts` pure.
- Keep usage and machine samples in `usageStore()`, never in workspace history. The hook never imports it; `history.ts` takes only the record types.
- A sample covers at most `GAP_INTERVALS` intervals; never fill a gap.
- A new field on `WindowView` or the export needs `docs/stats-export.md` and its sample updated in the same PR. `WindowView.limits` is required in `perf.json`.
- The usage interval is the root-only `perf.usage-interval-seconds`.
