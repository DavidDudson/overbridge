//! How one entry of a file's item list reads.

use ob_proto::gui::{ItemNote, ItemStatus};

#[must_use]
pub fn item_label(item: &ItemNote) -> String {
    let name = &item.name;
    let from = item.from.as_deref().unwrap_or_default();
    let said = match item.status {
        ItemStatus::Added => format!("added `{name}`"),
        ItemStatus::Removed => format!("removed `{name}`"),
        ItemStatus::Changed if item.signature => format!("changed signature of `{name}`"),
        ItemStatus::Changed | ItemStatus::Unknown => format!("changed `{name}`"),
        ItemStatus::Renamed => format!("renamed `{from}` to `{name}`"),
        ItemStatus::Moved => format!("moved `{name}` from {from}"),
    };
    let signature =
        if item.signature && matches!(item.status, ItemStatus::Renamed | ItemStatus::Moved) {
            ", signature changed"
        } else {
            ""
        };
    let guess = if item.guess { " (guessed)" } else { "" };
    format!("{said}{signature}{guess}")
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::added(ItemStatus::Added, None, false, false, "added `b`")]
    #[case::removed(ItemStatus::Removed, None, false, false, "removed `b`")]
    #[case::body(ItemStatus::Changed, None, false, false, "changed `b`")]
    #[case::signature(ItemStatus::Changed, None, true, false, "changed signature of `b`")]
    #[case::renamed(ItemStatus::Renamed, Some("a"), false, false, "renamed `a` to `b`")]
    #[case::moved(ItemStatus::Moved, Some("a.rs"), false, false, "moved `b` from a.rs")]
    #[case::a_guess_says_so(
        ItemStatus::Renamed,
        Some("a"),
        true,
        true,
        "renamed `a` to `b`, signature changed (guessed)"
    )]
    fn an_entry_says_what_happened(
        #[case] status: ItemStatus,
        #[case] from: Option<&str>,
        #[case] signature: bool,
        #[case] guess: bool,
        #[case] want: &str,
    ) {
        let item = ItemNote {
            status,
            name: "b".to_owned(),
            from: from.map(str::to_owned),
            signature,
            guess,
            start: 1,
            end: 1,
        };

        assert_eq!(item_label(&item), want);
    }
}
