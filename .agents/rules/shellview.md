---
paths:
  - "crates/ob-shellview/**"
  - "proto/fixtures/shellview/**"
---

- Read a command's structure from `src/ast.rs` (tree-sitter-bash). Never add a hand-written command lexer. A line that does not parse, or that the grammar is known to misread (`misjoined`, `drops_text`), is refused or over-detected, never passed. `split_command` accepts only the node kinds in `SIMPLE_KINDS`; add a case to its table before adding a kind.
- The JS tokenizers in `mods/compact-work/hooks` (`poll-gate.mjs`, `register.jsx`) stay hand-written: a mod loads no native parser, and they only meter polling and label removed files. Never gate a guard or history decision on them.
- Never call `Node::parent` in a walk (it re-descends from the root), and never match a pattern over everything before or after each quoted string: the guard runs on every call, and either costs the square of the command's length. Take parents from `ast::Links`, and give a pattern only the text it can reach.
- Drop a heredoc body only when its closing line is exactly the delimiter; otherwise keep the whole command visible.
- Classify what a check command checks only through `check_kind` (`src/kind.rs`), from the parsed program and subcommand. A provider's tool is a `tool_names` fact of its `ob-provider-*` crate (`src/vocab.rs` names the fields); only a generic tool is a table row here. Never add a repo's recipe name.
- Take provider tool names as a `Vocabulary` argument, filled from a binary's registry (`Registry::vocabulary`): no process global, no default, and never an empty one in a binary that guards. The one frozen exception is `ob-history`'s `legacy_words.rs`, which classes records written without a class.
- Keep `ob-shellview` free of overbridge dependencies. Use `regress` for patterns with ECMAScript semantics.
- Pass a command through `blank_comment_quotes` before a new lexer or rule reads it, so a quote in a comment opens nothing.
- Edit `proto/fixtures/shellview/corpus.jsonl` by hand with the behaviour change. `crates/ob-shellview/tests/corpus.rs` replays it in `just rs-test`.
- Compile patterns lazily: the first-call cost budget is 0.3 ms (`cargo run --release -p ob-shellview --example startup`).
- Keep one Rust copy of each quoting form in `quote.rs`: `shell_quote` (bare when safe) and `quoted` (always quoted). Import them; never write another.
- Keep lengths in UTF-16 units and whitespace as JavaScript defines it where output depends on them.

- Keep dev-shell resolution tool-agnostic: no repo, tool or nix names in code.
