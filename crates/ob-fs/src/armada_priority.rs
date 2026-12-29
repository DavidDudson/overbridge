//! The armada priority of each workspace and item, read from `<meta>/armada/*.json`.
//!
//! Lower goes first. Ordering is by armada priority, then the ticket's own class.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

/// An armada that sets none, and work in no armada.
pub const DEFAULT: u32 = 2;
/// The range an armada's priority is set in.
pub const HIGHEST: u32 = 1;
pub const LOWEST: u32 = 99;

/// Class ranks stay below this, so one number orders by armada first.
const CLASSES: usize = 1000;

/// One number that orders by `armada` first, then the class at `rank`; `sorted % 1000` is `rank`.
#[must_use]
pub fn sorted(armada: u32, rank: usize) -> usize {
    usize::try_from(armada.max(HIGHEST))
        .unwrap_or(1)
        .saturating_mul(CLASSES)
        .saturating_add(rank.min(CLASSES - 1))
}

/// The class rank `sorted` was made from.
#[must_use]
pub const fn class_of(sorted: usize) -> usize {
    sorted % CLASSES
}

/// The armada part of a `sorted` rank; 0 for a plain class rank and for none.
#[must_use]
pub fn armada_part(sorted: Option<usize>) -> usize {
    sorted.map_or(0, |rank| rank / CLASSES)
}

/// The armada part a row with no class takes beside `ranks`: the default armada's once any of them
/// carries one.
#[must_use]
pub fn unclassed_part(mut ranks: impl Iterator<Item = Option<usize>>) -> usize {
    if ranks.any(|rank| armada_part(rank) > 0) {
        armada_part(Some(sorted(DEFAULT, 0)))
    } else {
        0
    }
}

/// The priority of every member of an unfinished armada.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Priorities {
    by_workspace: BTreeMap<String, Option<u32>>,
    by_item: BTreeMap<String, Option<u32>>,
}

impl Priorities {
    #[must_use]
    pub fn of_workspace(&self, ws: &str) -> u32 {
        self.by_workspace
            .get(ws)
            .copied()
            .flatten()
            .unwrap_or(DEFAULT)
    }

    /// No unfinished armada holds anything.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_item.is_empty()
    }

    /// The priority of an item an unfinished armada holds, by `repo#id`.
    #[must_use]
    pub fn held_item(&self, key: &str) -> Option<u32> {
        self.by_item.get(key).map(|found| found.unwrap_or(DEFAULT))
    }

    /// By the item's `repo#id`.
    #[must_use]
    pub fn of_item(&self, key: &str) -> u32 {
        self.by_item.get(key).copied().flatten().unwrap_or(DEFAULT)
    }

    fn with(mut self, armada: &Value) -> Self {
        let items = armada["items"].as_array().map_or(&[][..], Vec::as_slice);
        let landed = |item: &Value| matches!(item["status"].as_str(), Some("merged" | "dropped"));

        if items.iter().all(landed) {
            return self;
        }
        let priority = armada["priority"]
            .as_u64()
            .and_then(|found| u32::try_from(found).ok())
            .map(|found| found.clamp(HIGHEST, LOWEST));

        for item in items {
            if let (Some(repo), Some(id)) = (item["repo"].as_str(), item["id"].as_str()) {
                hold(&mut self.by_item, format!("{repo}#{id}"), priority);
            }
            if let Some(ws) = item["workspace"].as_str() {
                hold(&mut self.by_workspace, ws.to_owned(), priority);
            }
        }

        self
    }
}

/// Of two armadas holding one member, the most urgent priority either sets.
fn hold(found: &mut BTreeMap<String, Option<u32>>, key: String, priority: Option<u32>) {
    let held = found.entry(key).or_default();

    *held = [*held, priority].into_iter().flatten().min();
}

/// Every armada's priorities; a file that does not read or parse is skipped.
#[must_use]
pub fn read(meta: &Path) -> Priorities {
    let Ok(entries) = std::fs::read_dir(meta.join("armada")) else {
        return Priorities::default();
    };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();

    files.sort();
    files
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .fold(Priorities::default(), |found, armada| found.with(&armada))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_of_unfinished_armadas_carry_its_priority() {
        let meta = tempfile::tempdir().expect("dir");
        let armada = meta.path().join("armada");
        std::fs::create_dir_all(&armada).expect("armada dir");
        std::fs::write(
            armada.join("night.json"),
            r#"{"priority":1,"items":[{"repo":"app","id":"7","status":"running","workspace":"a"}]}"#,
        )
        .expect("night");
        std::fs::write(
            armada.join("done.json"),
            r#"{"priority":9,"items":[{"repo":"app","id":"8","status":"merged","workspace":"b"}]}"#,
        )
        .expect("done");

        let found = read(meta.path());

        assert_eq!((found.of_workspace("a"), found.of_item("app#7")), (1, 1));
        assert_eq!((found.of_workspace("b"), found.of_item("app#8")), (2, 2));
    }

    #[test]
    fn a_member_of_two_armadas_takes_the_most_urgent_priority_set() {
        let meta = tempfile::tempdir().expect("dir");
        let armada = meta.path().join("armada");
        std::fs::create_dir_all(&armada).expect("armada dir");
        let held = r#""items":[{"repo":"app","id":"7","status":"running","workspace":"a"}]"#;
        for (name, priority) in [
            ("a", r#""priority":1,"#),
            ("b", ""),
            ("c", r#""priority":5,"#),
        ] {
            std::fs::write(
                armada.join(format!("{name}.json")),
                format!("{{{priority}{held}}}"),
            )
            .expect("armada");
        }

        let found = read(meta.path());

        assert_eq!((found.of_workspace("a"), found.of_item("app#7")), (1, 1));
    }

    #[test]
    fn the_armada_orders_before_the_class() {
        assert!(sorted(1, 12) < sorted(2, 0));
        assert!(sorted(2, 0) < sorted(2, 1));
        assert_eq!(class_of(sorted(3, 12)), 12);
        assert_eq!(
            unclassed_part([Some(sorted(1, 0)), None].into_iter()),
            armada_part(Some(sorted(DEFAULT, 0)))
        );
        assert_eq!(unclassed_part([Some(4), None].into_iter()), 0);
    }
}
