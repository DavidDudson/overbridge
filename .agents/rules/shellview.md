---
paths:
  - "crates/ob-shellview/**"
  - "proto/fixtures/shellview/**"
  - "src/check-scope.ts"
  - "src/shell.ts"
---

- Keep `ob-shellview` free of overbridge dependencies. Use `regress` for patterns with ECMAScript semantics.
- Edit `proto/fixtures/shellview/corpus.jsonl` by hand with the behaviour change. `crates/ob-shellview/tests/corpus.rs` replays it in `just rs-test`.
- Compile patterns lazily: the first-call cost budget is 0.3 ms (`cargo run --release -p ob-shellview --example startup`).
- Keep one Rust copy of `shell_quote` (`quote.rs`); `ob-guard`, `ob-check` and `ob-mux` import it.
- Keep lengths in UTF-16 units and whitespace as JavaScript defines it where output depends on them.

- Keep dev-shell resolution tool-agnostic: no repo, tool or nix names in code.
