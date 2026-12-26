---
paths:
  - "crates/**/*.rs"
  - "xtask/**/*.rs"
---

Apply these to new code and to code you change. Do not rewrite untouched code to fit them.

- Bind immutably and return new values (`fn with_x(self, ..) -> Self`, not `fn set_x(&mut self, ..)`). Use `mut` only for a local builder that does not escape its function, a measured hot path, or I/O state in a shell.
- Build values with iterator and `Option`/`Result` combinators, not loops that push or set flags. Keep a `for` loop for effects in a shell.
- Return `impl Iterator` when the caller streams the items. Collect only to store, sort, index or read them more than once.
- Turn a collection of fallible values into one with `collect::<Result<_, _>>()` or `collect::<Option<_>>()`, swap `Option` and `Result` with `transpose`, and accumulate with `try_fold`.
- Before looking up by key inside a loop over an unbounded collection (history records, PR rows, diff files, processes), index it once. Use `BTreeMap`/`BTreeSet` in core crates or where order matters, `HashMap`/`HashSet` otherwise. Search intervals with a sort and binary search. Leave a linear search over a short fixed table.
- Branch on enums, tuples and slices with `match`, `let-else` and guards, not `else if` chains. Turn a set of related flags into an enum.
- Reuse an existing port trait before declaring one. Give a trait one capability, make it generic over the row or key type instead of copying it per pane, and put helpers in a blanket-implemented extension trait.
- Do not add higher-kinded type emulation or a functional-programming framework crate. Put a combinator that `std` lacks next to its caller, and share it from a leaf crate once a second crate needs it.
