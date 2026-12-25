//! Refuse a list that could never finish.

use std::collections::BTreeSet;
use std::fmt;

use crate::Armada;

/// Why a list is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    Empty,
    Twice(String),
    Unknown { item: String, after: String },
    Cycle(Vec<String>),
}

impl fmt::Display for Fault {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => out.write_str("an armada needs at least one item"),
            Self::Twice(key) => write!(out, "{key} is listed twice"),
            Self::Unknown { item, after } => {
                write!(out, "{item} waits on {after}, which is not in the armada")
            }
            Self::Cycle(keys) => write!(out, "these wait on each other: {}", keys.join(", ")),
        }
    }
}

impl std::error::Error for Fault {}

/// Check keys are unique, every blocker is listed and no items wait on each other.
///
/// # Errors
/// The first [`Fault`] found.
pub fn check(armada: &Armada) -> Result<(), Fault> {
    if armada.items.is_empty() {
        return Err(Fault::Empty);
    }
    let mut keys = BTreeSet::new();

    for item in &armada.items {
        if !keys.insert(item.key()) {
            return Err(Fault::Twice(item.key()));
        }
    }
    for item in &armada.items {
        if let Some(after) = item.after.iter().find(|after| !keys.contains(*after)) {
            return Err(Fault::Unknown {
                item: item.key(),
                after: after.clone(),
            });
        }
    }

    acyclic(armada)
}

/// Peel off items whose blockers are all peeled; what stays is on or behind a cycle.
fn acyclic(armada: &Armada) -> Result<(), Fault> {
    let mut left: Vec<_> = armada.items.iter().collect();
    let mut peeled = BTreeSet::new();

    while !left.is_empty() {
        let before = left.len();

        left.retain(|item| {
            let free = item.after.iter().all(|after| peeled.contains(after));

            if free {
                peeled.insert(item.key());
            }
            !free
        });
        if left.len() == before {
            return Err(Fault::Cycle(left.iter().map(|item| item.key()).collect()));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::Mode;
    use crate::testing::armada;

    #[rstest]
    #[case::chain(&[("1", &[][..]), ("2", &["1"][..])], None)]
    #[case::diamond(&[("1", &[][..]), ("2", &["1"][..]), ("3", &["1"][..]), ("4", &["2", "3"][..])], None)]
    #[case::empty(&[], Some("an armada needs at least one item"))]
    #[case::twice(&[("1", &[][..]), ("1", &[][..])], Some("app#1 is listed twice"))]
    #[case::unknown(&[("1", &["9"][..])], Some("app#1 waits on app#9, which is not in the armada"))]
    #[case::itself(&[("1", &["1"][..])], Some("these wait on each other: app#1"))]
    #[case::cycle(
        &[("1", &["2"][..]), ("2", &["1"][..]), ("3", &[][..])],
        Some("these wait on each other: app#1, app#2")
    )]
    fn refuses_what_cannot_finish(#[case] items: &[(&str, &[&str])], #[case] want: Option<&str>) {
        let found = check(&armada(Mode::Merge, items)).err();

        assert_eq!(found.map(|fault| fault.to_string()).as_deref(), want);
    }
}
