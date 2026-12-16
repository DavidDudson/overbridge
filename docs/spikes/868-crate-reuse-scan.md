# 868: crate-reuse scan of ob-diff, the checkq glob matcher, ob-turn and ob-cache

Finishes the part of #862 that was not examined. Investigation only; no code changed. Evidence came from a scratch crate outside the repo
(globset 0.4.22, similar 2.7, diffy 0.4.2, lru 0.12.5, indexmap 2.15) run against the real inputs.

## Verdicts, ranked by value

| # | Area | Candidate | Verdict | Lines removed | New unique crates | New proc-macros | Must stay equal to TS twin |
| - | ---- | --------- | ------- | ------------- | ----------------- | --------------- | -------------------------- |
| 1 | `ob-diff/src/js.rs` `OrdMap` and `ob-cache` `by_key` + `order: VecDeque` | `indexmap` | **adopt** ([#872](https://github.com/DavidDudson/overbridge/issues/872)) | ~40 (OrdMap) + ~8 (ob-cache) | 0 (indexmap 2.15 is already in the Linux graph via h2) | 0 | first-insertion iteration order (JS `Map`); eviction skips keys with a flight in progress |
| 2 | `ob-diff/src/glob.rs` (64 LOC) | `globset` | keep | ~64 | 1 (`globset`; bstr, aho-corasick, regex-automata, regex-syntax, log, memchr are already in Cargo.lock) | 0 | `{a,b}` expansion, unclosed `{` taken literally; a `generated` glob must match the same files as TS |
| 3 | `ob-checkq/src/pass.rs` `mod glob` (~200 LOC, Bun semantics via `regress`) | `globset` | keep | ~200 | 1 | 0 | Bun.Glob exactly, see below |
| 4 | `ob-diff` parse.rs, analyze.rs (2885 LOC total) | `diffy`, `similar` | keep | 0 | 2 | 0 | `git diff -M` multi-file input with renames, mode lines, binary, `\ No newline`, new-file line numbers |
| 5 | `ob-cache` eviction | `lru` | keep | n/a | 1 (+hashbrown 0.15 duplicate) | 0 | oldest-inserted eviction, not least-recently-used |
| 6 | `ob-turn` ring | `indexmap`, `lru` | keep | 0 | 0 | 0 | 20-turn ring is a JSON file, `Vec::drain(..over)` |

Budget: `max-unique-crates = 270`, 263 at 2026-12-15. Only #2 and #3 would add anything (+1), and neither is recommended.

## Evidence

### ob-checkq glob vs `globset`

The `glob_matches_bun` table (102 cases) run through `GlobBuilder::new(p).literal_separator(true).backslash_escape(true)`: 9 differ, 3 more fail to compile where Bun matches nothing.

| Pattern, path | Bun (expected) | globset |
| ------------- | -------------- | ------- |
| `?`, `é` / `😀` | match | no match (byte, not char) |
| `a{,b}`, `a` | match | no match |
| `!a`, `b` and `!!a`, `a` | negation | no negation |
| `[[:alpha:]]`, `a` | no match | match (POSIX class) |
| `[\]]`, `]` | match | no match |
| `[é-ü]`, `ö` and `[😀]`, `😀` | match | no match |
| `[a`, `{a,b`, `[a-c` | match nothing | build error |

Bun parity is the point of the matcher (the TS twin calls `Bun.Glob`), so wrappers for negation, unclosed groups and non-ASCII would eat the saving.

### ob-diff vs `diffy` and `similar`

- `similar` generates diffs (and unified output); it has no unified-diff parser. Nothing to replace.
- `diffy::Patch::from_str` takes one file: on a real 3-commit `git diff -M` (194 KB, many files) it fails with `unexpected line in hunk body`; on the first file alone it parses, but keeps no `rename from/to`, `similarity index`, mode, binary or status lines, and gives no new-file line numbers per line. `parse_diff` (174 LOC) would have to split by `diff --git` and read those headers itself, then map `diffy` types back to `FileDiff`.
- Most of the 2885 LOC is not parsing: lexer.rs (587), analyze.rs (699) and render.rs (614) classify noise and render the mini diff, and have no crate equivalent.

### ob-cache and ob-turn

- ob-cache keeps a `HashMap` plus a `VecDeque` of keys and evicts the oldest key with no flight in progress (O(n) `position` scan). `lru` evicts by recency, which changes behaviour and cannot skip in-flight keys. `IndexMap` gives the same order in one structure (`shift_remove`): adopt, small.
- `ob-diff` `OrdMap` is a Vec of pairs with linear `update` and `bump`, used 15 times (stats.rs, render.rs): `IndexMap` is the same JS-`Map` order with O(1) lookup.
- ob-turn `ring.rs` has no container to replace: the ring is a JSON file of at most `TURN_RING_MAX = 20` turns, trimmed with `Vec::drain`.
- Out of scope but noted: `ob_view::Ordered` (a serde order-preserving Vec of pairs, last-duplicate-wins) could also become `IndexMap` with the `serde` feature; fold into #872 only if the duplicate-key behaviour matches.

## Tickets

- [#872 refactor(rust): replace ob-diff OrdMap and ob-cache insertion-order VecDeque with indexmap](https://github.com/DavidDudson/overbridge/issues/872)
