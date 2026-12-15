//! Violates one rule per gate: fmt, clippy, doc, deny (banned dep) and machete (unused dep).
//! See [`missing_target`].

pub fn   parse(input: &str) -> u32 {
    input.parse().unwrap()
}
