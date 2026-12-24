# Sources for persona-rust-best-practice

What each rule took from where. A rule with no entry here is not in the persona.

| Rules | Source | Taken |
|---|---|---|
| 1, 2, 3, 4, 5, 26 | [Rust API Guidelines checklist](https://rust-lang.github.io/api-guidelines/checklist.html) | C-STABLE, C-NEWTYPE, C-CUSTOM-TYPE, C-BUILDER, C-CONV, C-GETTER, C-ITER, C-STRUCT-PRIVATE, C-DTOR-FAIL, C-DTOR-BLOCK |
| 33 | same | C-CTOR: constructors are static inherent methods and do not do I/O |
| 1, 7, 8, 11, 24, 25, 27, 28, 29, 30, 32 | [Microsoft Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/agents/all.txt) | M-DONT-LEAK-TYPES, M-AVOID-WRAPPERS, M-ERRORS-CANONICAL-STRUCTS, M-APP-ERROR, M-PANIC-IS-STOP, M-PANIC-ON-BUG, M-UNSAFE, M-UNSOUND, M-SINGLE-ITEM-PATH, M-NO-GLOB-REEXPORTS, M-FFI-TRANSLATES, M-FEATURES-ADDITIVE, M-SMALLER-CRATES, M-WEASEL-WORDS |
| 8, 9 | [Effective Rust, Item 4: idiomatic error types](https://www.lurklurk.org/effective-rust/errors.html) | libraries return concrete error types, applications may use `anyhow`; implement `Error` with a source |
| 9, 12 | [PingCAP Rust style guide: errors](https://pingcap.github.io/style-guide/rust/errors.html) | keep cause chains, no `Option` as an error signal |
| 9 | [Materialize style guide](https://github.com/MaterializeInc/materialize/blob/main/doc/developer/style.md) | `thiserror` with `#[from]`/`#[source]`, not stringified errors |
| 13 | [Rust Design Patterns: anti-patterns](https://rust-unofficial.github.io/patterns/anti_patterns/index.html) | clone to satisfy the borrow checker |
| 14, 15, 16 | [Effective Rust, Item 8: references and pointers](https://www.lurklurk.org/effective-rust/references.html) | choose `Rc`/`Arc`/`RefCell`/`Mutex` deliberately |
| 18 | [Tokio `select!` docs](https://docs.rs/tokio/latest/tokio/macro.select.html) | cancel-safe and not cancel-safe operations; dropping and recreating a future must be a no-op |
| 19, 20 | [Tokio graceful shutdown](https://tokio.rs/tokio/topics/shutdown) | `CancellationToken` per task, `TaskTracker` close then wait |
| 23, 24 | [Effective Rust, Item 16: avoid unsafe](https://www.lurklurk.org/effective-rust/unsafe.html) | prefer safe abstractions, document the invariant, keep unsafe small |
| 27 | [PingCAP Rust style guide: modules](https://pingcap.github.io/style-guide/rust/modules.html) | util modules are a smell |
| 31 | [Microsoft RustTraining engineering book](https://microsoft.github.io/RustTraining/engineering-book/) | workspace-level dependency hygiene (chapter 6 and 8); the mechanical half is already in `deny.toml` |

## House judgement

Rules 6, 10, 17, 21 and 22 have no external source of their own: they are review experience. The experience covers a trait with one implementor, a catch-all error enum, a box where `impl Trait` fits, a blocking call on an async worker, an unbounded queue. Rule 21 is also the reason `std::thread::sleep` is disallowed in this repo's `clippy.toml`.

## Not here on purpose

Mechanically enforceable guidance (`unwrap_used`, `undocumented_unsafe_blocks`, `await_holding_lock`, `min_ident_chars`, `wildcard_imports`, `missing_errors_doc`, rustfmt options, `cargo deny` bans) belongs to the lint, format and CI gates. This persona holds only what those cannot check.
