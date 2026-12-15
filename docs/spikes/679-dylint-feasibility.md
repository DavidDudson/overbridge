# 679 dylint feasibility: decision record

Decision: **defer** (do not adopt dylint now; keep the `xtask arch` rules as the enforcement path).
Issue: [#679 spike(rust): dylint feasibility for type-aware architecture lints](https://github.com/DavidDudson/overbridge/issues/679), part of [#673 epic: Rust strictness and architecture rules](https://github.com/DavidDudson/overbridge/issues/673). Prototype only: nothing here is wired into `just`, CI or the workspace.

## What was built

[679-dylint/](679-dylint/) is a dylint library (outside the Cargo workspace, pinned `nightly-2026-10-01`, the nightly dylint 6.6.0 pins) with the two lints from the issue:

- `primitive_in_pub_api`: an integer, float, `String` or `str` anywhere in the resolved signature of an exported function, through type aliases, generic arguments, references and trait bounds (`impl Into<u64>`). Trait impls are exempt (`From<u64> for Bytes` is the sanctioned conversion).
- `pub_invariant_ctor`: an exported inherent function returning `Self` on a type that also has a `TryFrom` or `FromStr` impl.

`ui/main.rs` holds the cases (alias, generic, bound, reference, constructor, clean, private); `ui/main.stderr` is the blessed output: 9 findings, none on the clean and private cases. `pub_invariant_ctor` fires on the constructor fixtures and finds nothing in the real crates (no type there has both a checked and an infallible constructor).

## Numbers

Measured 2026-12-15, Linux x86_64, 16 threads, workspace at the stack's layer 1 (19 crates, 113 non-test source files).

| What | Result |
| --- | --- |
| Nightly toolchain (`rustc`, `cargo`, `rust-std`, `rustc-dev`, `llvm-tools`) | 292 MB download, 1.5 GB on disk, 75 s to fetch and install |
| `cargo install cargo-dylint dylint-link` | 31.5 s wall, 284 CPU-s |
| Driver build (once per toolchain, by `dylint`) | 18 s |
| Lint library, clean build | 5.9 s wall, 50 CPU-s, 655 MB `target/`, 71 MB `.so` |
| Lint run over the workspace | 8.3 s wall, 58 CPU-s (a clean `cargo check` of it is 7.8 s, see `arch/budget.toml`) |
| Findings on the workspace | 320 `primitive_in_pub_api`, 0 `pub_invariant_ctor` |

### What the syntactic check misses

Stand-in for the `xtask` `syn` rule (the rule itself, [#677 feat(rust): xtask arch checker](https://github.com/DavidDudson/overbridge/issues/677), has not landed): a scan of every `pub fn` signature outside trait impls and test modules for a primitive type name. It found 276. Against dylint's 320:

| Group | Count | Meaning |
| --- | --- | --- |
| Both | 275 | agree |
| dylint only, `pub const fn`, `async fn` or `unsafe fn` | 36 | gap in the stand-in; a real `syn` visitor sees them |
| dylint only, primitive behind a `type` alias | 9 | the type-aware wins: `EstimateStore`, `QueueOverrides`, `ByPid`, `Clock`, and the functions using them (`read_estimates`, `read_overrides`, `read_tickets`, `by_pid_of`, `new`, `system_clock`; `route` in `crates/ob/src/lib.rs` was flagged and not triaged) |
| scan only | 1 | `ob-mcp` `keys() -> impl Iterator<Item = &str>`: dylint misses a primitive inside a return-position `impl Trait`; type-aware is not complete without extra code |

So a `syn` check with the `const`/`async`/`unsafe` forms covers 311 of 320 (97%). The 9 it would miss are all aliases declared in the workspace, which a `syn` pass can resolve by collecting `type X = ...` items per crate. Aliases re-exported from another crate are the case it cannot see; none occurs yet.

## Cost of adopting

- **A second toolchain.** The nightly pin `2026-10-01` is older than the window of the flake's `rust-overlay` input (nightlies from 2026-10-21 on), so `rust-bin.nightly."2026-10-01"` does not exist: Nix would need a fixed-output fetch of the tarballs with their hashes, or a different nightly with a matching `clippy_utils` revision. CI needs the same 292 MB again, cached.
- **It assumes rustup.** `dylint_testing` runs `rustup which rustc`, the driver build reads `RUSTUP_TOOLCHAIN`, and `dylint-link` needs it too. Without rustup (this machine's dev shell) the spike needed two shims (`rustup which`, and a `cargo` that drops `+toolchain` and sets `RUSTUP_TOOLCHAIN`), a 64-bit `libz.so.1` on `LD_LIBRARY_PATH`, and `dylint-link` on `PATH`. The dev shell would need `pkgs.rustup` or those shims kept in the repo.
- **Upgrades are code changes, not bumps.** Porting the library from the template's API to this nightly took eight edits in about 120 lines: `skip_norm_wip()` after `instantiate_identity()` (types are `Unnormalized` now), `register_late_pass` became `register_late_lint_pass` taking a closure, `cx.lint` is gone (use `clippy_utils::diagnostics`), `trait_id_of_impl` and `predicates_of` are gone, `declare_lint!` moved crates, and the `String`/`FromStr` diagnostic items did not resolve (matched by path instead). `dylint_linting` itself carries 26 `rustversion` shims, with breaking moves on 2026-06-22, 2026-06-27 and 2026-08-21. Upstream's pin (2026-10-01) is ten weeks behind the latest nightly (2026-12-13): a repo using dylint runs the compiler that dylint supports, not the one it chooses.
- Not measured: a real upgrade across two Rust releases (dylint has no newer pin to move to).

## Decision

Defer. Misses are few (9 of 320, all workspace-local aliases) and the `syn` rules can close them; the price is a second nightly, a rustup dependency Nix does not have, and a lint library that breaks on rustc moves. Revisit when either:

1. after `ob-units`/`ob-ids` land and the `xtask` rules run, a review finds type-aware misses the alias resolver cannot reach (re-exported aliases, `impl Trait` returns, `dyn` through a re-export); or
2. dylint's pin reaches within a month of the nightly in `rust-overlay`, and the dev shell carries rustup or equivalent.

## Reproduce

```sh
cargo install cargo-dylint dylint-link --root "$D/root" --locked
# nightly-2026-10-01 with rustc-dev and llvm-tools from static.rust-lang.org/dist/2026-10-01/, install.sh --prefix="$D/nightly"
export PATH="$D/shim:$D/nightly/bin:$D/root/bin:$PATH" RUSTUP_TOOLCHAIN=nightly-2026-10-01-x86_64-unknown-linux-gnu
cd docs/spikes/679-dylint && cargo test          # ui test; BLESS=1 to rewrite ui/main.stderr
cargo dylint --lib ob_lints -- --workspace --locked   # from the repo root, with DYLINT_LIBRARY_PATH=docs/spikes/679-dylint/target/debug
```
