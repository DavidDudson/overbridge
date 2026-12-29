---
paths:
  - "crates/ob-diff/**"
  - "crates/ob-diffview/**"
  - "crates/ob-items/**"
  - "crates/ob-git/**"
  - "crates/obd/src/diff_items.rs"
  - "crates/ob-work/src/viewer/**"
  - "crates/ob-work/src/local_review/**"
  - "crates/ob-localreview/**"
---

- Keep `ob-items` pure and out of anything the hook loads: it links the grammars. It yields a whole list or `None`, never a partial one, and a match by similarity sets `guess`, on which no view hides code. Each side is parsed once, in `changes`, which also returns both item lists; a caller never parses a side again. Analyse the files of a diff in parallel, never one after another. A new language is a `Language` variant, its grammar and its node kinds in `parse`.
- Keep `ob-diff` pure and deterministic: no I/O, no async. Match paths through `ob_glob::Paths`, never a regex or a hand-written matcher. It is the one diff crate; GUI diff views take `AnalyzedFile`/`SideRow` from it.
- Exempt agent instruction files (`rules::is_instruction_file`) from every noise rule: add a new tool's file name or folder to the patterns there.
- Send a GUI what `ob-diff` hides as `DiffNotes` beside the diff text it was read from (`obd::diff_notes`); a frontend never classifies noise itself.
- Derive token facts inside `analyze` (`syntax`, `facts`), never from a caller. A new language is a `Syntax` row. A hunk the scanner cannot lex to a clean end is judged by the line patterns alone; layout verdicts stay with `lexer::format_only`.
- Match JS semantics where the goldens do: ASCII `\w`/`\d`, JS `trim` (BOM included), insertion-ordered maps (`js::OrdMap`), `Math.round`. The `regex` crate has no lookaround; use class differences or hand-written checks.
- `tests/golden.rs` must reproduce `tests/golden/cases.json` byte for byte. A new rule needs a new case there.
- Keep parse and analysis of a 5,046-line diff under 20 ms p50.
- `ob-diffview` is pure data: layout rows hold indices, never text. Keep the local review chunk model there (`chunk.rs`); never make the CLI review depend on `ob-gui-diff`. `word_spans` marks a pair with a line over `MAX_LINE_BYTES` changed whole. `SpanCache` keys by a hash of both lines.
- Keep layout and cold viewport under the 16.7 ms frame (`cargo run --release -p ob-diffview --example bench` fails otherwise).

- Run writes through the `git` CLI under a hard time limit (`CliGit`). Never write through gix.
- A `GixGit` read returns `None` when gix cannot tell, and `Git` then asks the CLI.
- Keep the guards against losing work (`has_unpushed`, `has_stash`, `contained_in_pr_head`) fail-safe on a git error. A missing worktree gets a neutral answer.
- Pick the gix or CLI backend per operation in `Backends::BENCHMARKED`. Keep gix only when its p50 is at most half the CLI's (`cargo run --release -p ob-git --example bench -- <repo>`). Stay on the CLI for `has_unpushed`, `commits_past`, `is_dirty` and `changed_files`.
- Add a case to `tests/it/parity.rs` for every gix read: build a fixture repo with the real CLI and assert the same literal answer from both backends.
- Keep gix at `default-features = false, features = ["revision"]`.

- Keep the diff modules that the hook loads light.
- Never write `diff-view` or `diff-focus` state from the targeted diff panel. A test enforces this.
- Add a noise rule in `ob-diff` (`rules`, `analyze`) with a case in `crates/ob-diff/tests/golden/cases.json`. Show what you cannot prove is noise, never trust a marker the diff itself adds, and keep `Noise` in step with the README.
- Keep both paths working in `ob-diff`: token facts and the line-pattern fallback.
- Decide what the Local review tab lists only in `ob_localreview::review_row`: the GUI list and `local_review_status` share it, and a new drop is an `Unlisted` variant.
- `diff.context`, `diff.relaxed-context` and `diff.generated` are root-only config.
- Keep the terminal row modules (`term`, `words`, `rows`) free of I/O.
- Read `review-held` files only through `ob_findings::held`, which `ob-work` and obd share. obd puts them on every diff view but a turn, naming the repo of their PR.
- A new `RingTurn` field goes in `ob_turn::ring` and the turns panel. A new turn `Category` goes in `Category` and `classify` in `ob_turn::category`.
