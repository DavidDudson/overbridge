---
paths:
  - "crates/ob-history/**"
  - "crates/ob-history-native/**"
  - "crates/ob-turn/**"
  - "proto/fixtures/turn/**"
  - "crates/ob-history/src/export/**"
  - "crates/ob-shellview/src/bash_pattern.rs"
  - "docs/stats-export.md"
---

- Keep `ob-history` free of `ob-config`. `ob-history-native` (layer 2) reads config, state and the local UTC offset and calls `ob-history`; `ob` and `ob mcp` ask obd first (`ob/src/history_serve.rs`) and fall back to `serve_cli`.
- Deny `as_conversions` and `wildcard_enum_match_arm` in `ob-history`. Cast through the checked helpers in `num.rs`. Print numbers the way JavaScript does.
- Keep output byte-identical to the goldens in `crates/ob-history/tests/golden` (`views`, `edge`, `rec`, `idle`, `perf`, `claimed`, `export`). Change a golden only with a deliberate output change, by hand or re-recorded from `ob history`; never edit output to fit a golden.
- Add a view as a module beside `hooks.rs`, a `views.rs` arm and a golden case. A view that `run` does not fold returns `Ran::NotPorted` (exit 3).
- End a workspace's open stage span at its `removed` record, or at its last record when `state.json` does not list it.
- Price a CI job only through `ci_prices.rs`: an unpriced runner is `None`, never 0.
- Keep the capacity rule pure in `capacity.rs` and the active count in `ob-fs/src/capacity.rs`. `<meta>/capacity.json` is derived from the history and safe to delete.
- Fold the perf views from per-source parts (`parts.rs`), with a stored log or the files alike. A part must answer for any later `now` without its lines, keeping whole records only for the longest bounded window and compact projections for all time. Hold a `Record` under 256 bytes (box a large variant, put a rare hook field in `Rare`) and share the strings held records repeat; `examples/perf_mem_bench.rs` in `obd` measures what a rebuild keeps. Bake only prices into a part and drop the parts when they change. Parse at most `WIDTH` sources at once.
- Keep `Logs::stamp` changing on every append and prune, and answer none when the source cannot tell without reading; hold no part without a stamp. Keep `tests/perf_parts.rs` green.
- Read a fold that drops every row before its `since` through `Logs::lines_from`, which skips the boundary query.
- Read a windowed view through `Logs::lines_since` (`store::records_since`); a fold that looks further back than `LOOKBACK_MS`, a `stage` or `removed` record or the oldest row asks for that reach itself. The perf parts fold all of history, so they read `Logs::lines`.
- Make `serve_cli` always answer `Served { code, out, err }`. Print usage errors, unknown flags and unreadable files as `overbridge: <message>` on stderr with exit 1.
- Keep `links.rs` free of `gh` lookups outside the online export. Bound every `gh` call (`run_gh`, 30 s). A failing `gh` keeps the snapshot's earlier value.
- Keep the snapshots of unclaimed workspaces fresh through `backfill.rs`: apply the merges obd noted in `pr-times.json`, and cap and space the online lookups. Record PR times only from reads obd already makes.
- Write `export` by tmp and rename, mode 0600 (folder 0700). Never write the perf views to disk. `ob-history perf` takes its prices, links, working hours and claims from the `--deps` file; keep `tests/perf_golden.rs` green.
- Keep `tests/native_golden.rs` replaying every `ob-history` golden through `serve_with`.

- Build the worktree tree object through a throwaway `GIT_INDEX_FILE`; never touch the repo's own index. Put every git call under a 10 s limit and the repos at the turn's start under a 15 s budget. The turn's end waits on `close_turn`, so all of its git calls share one 5 s deadline.
- `Seed::Index` copies the worktree index, keeping its mtime so git re-reads files written since. It must fall back to `Seed::Head` when the copy or `add -A` fails, or when the index holds an assume-unchanged, skip-worktree or fsmonitor-valid entry. Both seeds must write the same tree; keep the test that asserts it.
- Keep the ring file, diff cache (same sha1 file names and `focused_diff_args`), usage and context parsers compatible with the files an earlier release wrote.
- Keep `prompt_title` cutting on UTF-16 units and dropping a surrogate pair the cut would split.
- Keep `proto/fixtures/turn/corpus.json` the source of truth, edited by hand; `crates/ob-turn/tests/corpus.rs` replays every case. `tests/snapshot.rs` runs against real repositories.
- Record the handling turn on an inbox event (`turnAt`) only while the ring's newest turn is open. A wake fires no prompt hook, so `ob-hook`'s inbox waiter opens the turn before it delivers.
- Skip snapshots when `OVERBRIDGE_NO_TURN_SNAPSHOT` is set (`Options::from_env`).

- Never store prompt text, Bash text or secrets in history. Store tool names and a command class. Only `overbridge check` records keep a command line, redacted by `crates/ob-shellview/src/redact.rs`.
- Put a new history field in `ClaudeRecord` and the hook's enrichment.
- Read a turn's category from its `turn` record (`ob-history/src/asked.rs`); never classify in a reader, since history holds no prompt. A check joins the turn open when it was queued, and a later `turn` line with the same `startedAt` wins. Its `at` is when the turn ended, so a window keeps it like any record.
- Keep `bash_pattern.rs` storing the shape of a call, never its words.
- Keep `docs/stats-export.md` and its sample in step with `DenialRecord` and the export lines.
- Add a Work sort key to `Keyset.worklist` so the legend, help panel and bindings clash check follow.

- Never store prompt text, Bash text or secrets in history, the perf views or the export. Human input wording lives only in `<meta>/human-input/<ws>.jsonl` and ask wording (questions, options, answers) only in `<meta>/asks/<ws>.jsonl` (both 0600), redacted and size-capped; `OVERBRIDGE_NO_HUMAN_TEXT` stores none.
- Keep the `tasks` record to counts. Keep tasks out of the perf views.
- Keep usage and machine samples in `usageStore()`, never in workspace history. The hook never imports it.
- A sample covers at most `GAP_INTERVALS` intervals; never fill a gap.
- A new field on `WindowView` or the export needs `docs/stats-export.md` and its sample updated in the same PR. `WindowView.limits` is required in the perf views.
- The usage interval is the root-only `perf.usage-interval-seconds`.
- Keep process spawns in the usage store (`@spawns`, `ob-machine` `spawns_record.rs`): program, known subcommand word, caller and bucket, never an argument, path or environment value. A word is kept only when `ob_meter::spawns` lists it. Count a new spawn site with `ob_meter::count_spawn`.
