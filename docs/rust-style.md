# Rust style guide

Short version of the rules in the design section of [#673 epic: Rust strictness and architecture rules](https://github.com/DavidDudson/overbridge/issues/673). The lint config enforces most of it; this page says what to write instead. Every code block below except the wire snippet is compiled and its tests run by `cargo test -p xtask --test guide`, so an example cannot rot. The lint config is `[workspace.lints]` in `Cargo.toml`, `clippy.toml`, `rustfmt.toml` and `deny.toml`; `arch/budget.toml` caps dependencies (`just rust-budget`).

## The ten rules

1. A quantity or an identifier is a type, never a bare primitive. `Bytes`, not `u64`; `WorkspaceName`, not `String`.
2. Fields are private. Invariants are held by the constructor, which is `TryFrom` or `FromStr`.
3. Convert with traits: `From` (lossless), `TryFrom` (can fail), `FromStr` (text), `AsRef` (borrow), `Display` (print). No `parse_x`/`to_y` free functions, no `as`, no `Deref` on newtypes.
4. One small trait per capability; impl it next to the type; generics before `dyn`.
5. Errors are enums made with `thiserror`, one set per crate, wrapped by the crate above it (see Errors below), returned, never thrown. No `unwrap`, `expect`, `panic!`, `unreachable!`, `todo!`, indexing, `println!`, `dbg!`.
6. Core code is a pure function of its arguments. Effects are values (`Effect`) the shell runs.
7. Iterators and `Option`/`Result` combinators over loops and flags. New value in, new value out.
8. Write the code, not a macro. The only in-house macros build newtypes.
9. Tests are tables of literals. Integration tests return `Result` and use `?`.
10. Silence a lint only with `#[expect(lint, reason = "...")]` and expect the reviewer to ask.

## A unit and an identifier

```rust
//! Units and identifiers.
use core::fmt;
use core::str::FromStr;

use thiserror::Error;

/// A count of bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Bytes(u64);

impl From<u64> for Bytes {
    fn from(raw: u64) -> Self {
        Self(raw)
    }
}

impl From<Bytes> for u64 {
    fn from(bytes: Bytes) -> Self {
        bytes.0
    }
}

impl core::ops::Add for Bytes {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }
}

impl core::iter::Sum for Bytes {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Self(0), |acc, next| acc + next)
    }
}

/// A point in time or a span, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Millis(u64);

impl From<u64> for Millis {
    fn from(raw: u64) -> Self {
        Self(raw)
    }
}

impl core::ops::Sub for Millis {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }
}

/// A whole percentage in `0..=100`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Percent(u8);

/// A percentage was above 100.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("{0} is not a percentage (0..=100)")]
pub struct PercentError(u64);

impl TryFrom<u64> for Percent {
    type Error = PercentError;

    fn try_from(raw: u64) -> Result<Self, Self::Error> {
        u8::try_from(raw)
            .ok()
            .filter(|v| *v <= 100)
            .map(Self)
            .ok_or(PercentError(raw))
    }
}

impl fmt::Display for Percent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}%", self.0)
    }
}

/// Why a workspace name was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum NameError {
    /// The name was empty.
    #[error("workspace name is empty")]
    Empty,
    /// The name held a character outside `[a-z0-9-]`.
    #[error("workspace name has invalid character {0:?}")]
    BadChar(char),
}

/// A validated workspace name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkspaceName(String);

impl FromStr for WorkspaceName {
    type Err = NameError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        if raw.is_empty() {
            return Err(NameError::Empty);
        }
        raw.chars()
            .find(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-'))
            .map_or_else(
                || Ok(Self(raw.to_owned())),
                |bad| Err(NameError::BadChar(bad)),
            )
    }
}

impl AsRef<str> for WorkspaceName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}
```

What to notice:

- `Bytes` has no public field and no `Deref`. `From<u64>` is total, so `From` is the right trait; `From<Bytes> for u64` is the one way out.
- `Add` is implemented with `saturating_add`, so the operator cannot overflow or panic. Raw `+` on `u64` would be denied.
- `Percent` cannot be built out of range. The error carries the offending value, not a string. `TryFrom<u64>` because 101 is a value error, not a text error.
- `WorkspaceName` is `FromStr` because it comes from text, and `AsRef<str>` lends the inside without exposing `String`.
- `Copy` is derived wherever it is free (`missing_copy_implementations` asks for it).

### Wire to model

The edge converts once and never again. Raw types live in `ob-wire`:

```rust,ignore
// ob-wire: raw on purpose. The only crate where u64 means "a percentage".
#[derive(serde::Deserialize)]
pub struct PaneDto { pub percent: u64 }

impl TryFrom<PaneDto> for Pane {
    type Error = PercentError;

    fn try_from(dto: PaneDto) -> Result<Self, Self::Error> {
        Ok(Self { percent: Percent::try_from(dto.percent)? })
    }
}
```

For types that deserialize directly, use `#[serde(try_from = "u64", into = "u64")]` on the model type so an invalid value cannot be decoded. (Shape shown, not compiled: `serde` is not in the scratch crate.)

## Behaviour behind a trait, effects as data

```rust
//! View logic.
use ob_units::{Bytes, Millis};

/// Port: the current time. The shell implements it; core never reads a clock.
pub trait Clock {
    /// Now, in milliseconds since an arbitrary epoch.
    fn now(&self) -> Millis;
}

/// A session is stale when it has been quiet longer than `limit`.
#[must_use]
pub fn is_stale(clock: &impl Clock, last_seen: Millis, limit: Millis) -> bool {
    clock.now() - last_seen > limit
}

/// Total size of a set of chunks.
#[must_use]
pub fn total(chunks: &[Bytes]) -> Bytes {
    chunks.iter().copied().sum()
}
```

- `Clock` is a port. Core takes `&impl Clock` (static dispatch); `ob-io` has the real one, tests have `Fixed`. `Instant::now` is a clippy error in core.
- `total` is an iterator pipeline: `iter().copied().sum()` works because `Bytes` implements `Sum`. No loop, no `mut`.
- A state machine is `fn update(&State, Event) -> (State, Vec<Effect>)`. The GPUI entity stores `State`, calls `update`, runs the `Effect`s. The example from the scratch crate:

```rust
/// State of a counter pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    /// Bytes seen.
    pub seen: Bytes,
}

/// Something that happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A chunk arrived.
    Chunk(Bytes),
    /// Reset.
    Reset,
}

/// Something to do, as data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Repaint.
    Paint,
}

/// Pure transition.
#[must_use]
pub fn update(state: &State, event: Event) -> (State, Vec<Effect>) {
    match event {
        Event::Chunk(n) => (
            State {
                seen: state.seen + n,
            },
            vec![Effect::Paint],
        ),
        Event::Reset => (
            State {
                seen: Bytes::from(0_u64),
            },
            vec![Effect::Paint],
        ),
    }
}
```

## Errors

Every library crate fails with its own typed errors, and a higher crate wraps the lower one. `anyhow` lives only in a binary's `main.rs`. `cargo xtask arch` counts the escapes (`panic-allow`, `stringly-error`, `anyhow-in-lib`, `assert-in-src`) against per-crate ceilings in `arch/arch.toml`; a ceiling only goes down.

- One `thiserror` enum per crate in `src/error.rs`, or per module when the module has its own failure domain. No `Result<_, String>`, `Result<_, &str>` or `Result<_, Box<dyn Error>>` in a function or port trait.
- Wrap the lower crate's error with `#[from]` when one call site maps to one variant. When the same lower error can come from several places, use a struct variant with a `#[source]` field and the context (path, id) so `?` does not hide where it failed.
- Ports (`*Deps` traits) return the crate's enum or an associated `type Error`; fakes return the same enum.
- The edge (`main`) maps an error to an exit code and a message once.
- No `assert!` outside tests: return a variant. `const { assert!(..) }` is a compile-time check and fine.

Without `unwrap`:

```rust,ignore
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("cannot read {path}")]
    Read { path: PathBuf, #[source] source: std::io::Error },
    #[error(transparent)]
    Config(#[from] ob_config::ConfigError),
    #[error("no workspace named {0}")]
    Missing(String),
    #[error("a lock was poisoned while {0}")]
    Poisoned(&'static str),
}

// An invariant: let-else returns a variant instead of unwrap.
let Some(ws) = state.workspaces.get(name) else {
    return Err(LoadError::Missing(name.to_owned()));
};
// A lock over plain data: take the guard back from a poisoned lock.
let counts = counts.lock().unwrap_or_else(PoisonError::into_inner);
// A lock over state with cross-field invariants: report it.
let state = state.lock().map_err(|_| LoadError::Poisoned("updating state"))?;
// A conversion that cannot fail where it is used: saturate or return a variant.
let len = usize::try_from(bytes).unwrap_or(usize::MAX);
// A literal pattern: keep the Result and surface it.
static HUNK: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| Regex::new(r"^@@ "));
```

## Tests

Tables of literals, deterministic, short names. Expected values never come from the code under test.

```rust
#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(Millis);

    impl Clock for Fixed {
        fn now(&self) -> Millis {
            self.0
        }
    }

    #[test]
    fn stale_table() {
        let clock = Fixed(Millis::from(10_000_u64));
        let cases = [
            (9_000_u64, 500_u64, true),
            (9_800, 500, false),
            (10_000, 0, false),
        ];
        for (seen, limit, want) in cases {
            assert_eq!(
                is_stale(&clock, Millis::from(seen), Millis::from(limit)),
                want,
                "seen={seen}"
            );
        }
    }

    #[test]
    fn total_sums() {
        let chunks = [Bytes::from(3_u64), Bytes::from(4_u64)];
        assert_eq!(u64::from(total(&chunks)), 7_u64);
    }
}
```

Unit tests may `unwrap` (clippy `allow-*-in-tests`). Helpers in `tests/*.rs` may not, because the allowance does not reach them (verified): return `Result<(), SomeError>` and use `?`.

## What not to write

| Instead of | Write |
| --- | --- |
| `fn parse_percent(s: &str) -> Option<u8>` | `impl FromStr for Percent` |
| `fn to_bytes(x: Kib) -> u64` | `impl From<Kib> for Bytes` |
| `x as u32` | `u32::try_from(x)?` with a named error variant |
| `pub struct Bytes(pub u64)` | private field; `From`/`TryFrom` in, `From<Bytes> for u64` out |
| `impl Deref for WorkspaceName` | `impl AsRef<str> for WorkspaceName` |
| `v[0]` | `v.first()` and handle `None` |
| `Result<T, Box<dyn Error>>`, `anyhow` | a `thiserror` enum |
| `static CACHE: Mutex<..>`, `OnceLock` | pass the state in; the shell owns it |
| `SystemTime::now()` | take `&impl Clock` |
| `HashMap` in core | `BTreeMap` (deterministic order) |
| `#[allow(x)]` | fix it, or `#[expect(x, reason = "...")]` |
| `fn set_x(&mut self, ..)` in core | `fn with_x(self, ..) -> Self` |
| a loop that pushes into a `Vec` | `.map(..).collect::<Vec<_>>()` |

## Layout and naming

- Module files use the `foo.rs` + `foo/` form (`self_named_module_files`), not `foo/mod.rs`.
- Import order: `std`/`core`, external crates, `crate`/`super`, each group separated by a blank line (not enforced: grouping options are nightly-only).
- No single-character names: `line`, not `l`; `Item`, not `T` (`min_ident_chars`, threshold 1, empty allow-list, so even `i`, `x` and generic `T` are flagged). There is no allow-list; name the thing.
- Type names are nouns, trait names are capabilities (`Clock`, `Label`), error enums end in `Error` and are never named just `Error` (`error_impl_error`).
- A doc comment is one sentence that says what the item is. Errors-returning public functions have an `# Errors` section (`missing_errors_doc`).
- One `impl` block per type for inherent methods (`multiple_inherent_impl`).