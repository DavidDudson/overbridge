---
paths:
  - "crates/ob-argv/**"
  - "crates/ob-units/**"
  - "crates/ob-ids/**"
  - "crates/ob-fs/**"
  - "crates/ob-spawn/**"
  - "crates/ob-cache/**"
---

- Keep `ob-argv` at layer 1 with no overbridge dependencies.
- Keep `ArgError`'s `Display` equal to the text Node's `util.parseArgs` throws (unknown option with its `place it at the end of the command after '--'` hint, missing value, ambiguous option-like value, value given to a flag). A value is option-like when it is longer than one character and starts with `-`; an empty string is a value.

- Use `ob-units` types (`Bytes`, `Tokens`, `Count`, `Millis`, `Percent`, `Ratio`) for quantities and `ob-ids` types (`WorkspaceName`, `RepoName`, `BranchName`, `SessionId`, `PrNumber`, `IssueNumber`, `AbsPath`, `RelPath`, `RepoSlug`) for names in new Rust code. No bare primitives.
- Keep raw arithmetic inside `ob-units`; it is the only crate allowed it. Keep `Ratio` the one audited int-to-float cast.
- Keep fields private, with no `Deref` and no fallible `new`. Build values with `FromStr` or `TryFrom` and a specific error type.
- Keep `WorkspaceName` and `RepoName` validation equal to the workspace-name rules the CLI has always used, and `BranchName` to the `git check-ref-format` rules.
- Keep each `quantity!`/`id!` macro under 60 lines, with an expansion test on a fresh type.
- Give every `FromStr`/`TryFrom` a `ob-testkit::laws` call (`fromstr_display_roundtrip`, `fromstr_table`, `tryfrom_table`) with literal accept and reject tables. Laws tests return `Result<(), LawViolation>` and use `?`.
- Keep both crates in `[core]` of `arch/arch.toml`.

- Resolve the workspaces root only through `ob_fs::resolve_root` or `find_root`, so every binary agrees and an empty `OVERBRIDGE_ROOT` is unset.
- Write shared files only through `ob-fs`: no `fs::rename` outside it (`rg 'fs::rename\(' crates` finds only `ob-fs`). A crate that writes a shared file depends on `ob-fs`. Rewrite a file a person or another program also owns (`.claude.json`, the root `config.yml`) with `write_shared`, which keeps its mode and symlink, under a `StateLock`. Clear a stale lock only through `set_stale_aside`, never by removing it in place.
- Each tool writes its own section of the outcome record (`ob_fs::outcome`) as its step finishes: best effort, redacted by the writer, within the module's bounds, and never copied into history, stats or perf. An absent section reads as not recorded. `end.answers` holds question wording: keep it out of the list's search text too.
- Keep `ob-fs` byte-compatible with the files an earlier release wrote, because old and new processes can write one file at once.
- Lock: `create_new` on `<meta>/state.lock`, stale after 60 s by mtime, retried every 50 ms for 15 s. Inject the clock and sleep through `Pace` so tests never wait.
- Name temp files `<path>.<n>.<pid>.tmp`: the reaper reads the last segment as the pid, and the counter keeps unlocked writers apart. Use `write_atomic_mode` for 0600 files so they are never wider. Use `move_path` for moves.
- Write JSON as `JSON.stringify(v, null, 2) + "\n"` with key order kept (`serde_json` `preserve_order`). `update_json` never overwrites an unparsable file and writes nothing when the change returns `Err`.
- Append jsonl in one `write` on an `O_APPEND` 0600 handle so lines never interleave. Readers skip blank, torn, non-UTF-8 and wrong-typed lines.
- Keep `tests/interop.rs` passing: two concurrent writers lose and tear nothing.

- Wait on a child only through `ob_spawn::wait_within`, `wait_or_terminate` (a child that must clean up), `run`, `capture`, `capture_group`, `output_within`, `output_reading` (the child inherits a handle as fd 0), `output_capped` or `output_unless` (no time limit, killed when a flag is set). Do not hand-roll a timeout loop and do not add a `wait-timeout` crate.
- Read a child's pipes through `run`, `capture`, `capture_group`, `output_within` or `output_capped`. Never join a pipe reader without a time limit: a grandchild can hold the pipe open.
- Find a program on `PATH` only through `ob_spawn::find_program`, and test a file for an execute bit with `ob_spawn::is_executable`. A search over an injected probe or relative to a run folder keeps its own walk and uses that test.
- `ob-spawn` has no dependencies. Keep it that way.
- `ob-checkq/run.rs` `supervise` keeps its own loop: it is a CPU-stall watch with group kill, not a timeout.

- Keep `ob-cache` free of an async runtime. Use `std` only; tokio is a dev-dependency for tests.
- Take time from the injected `Clock`; tests use `ManualClock`, never a sleep.
- Decide hit, stale, share, fetch or back off synchronously inside `get`. The fetch runs only when something polls the flight, so a caller must spawn the `Refresh` future of a stale-while-revalidate call.
- Keep `tests/server_cache.rs` passing without sleeps. Settle fetches by hand through `oneshot` gates.
