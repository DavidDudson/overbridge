//! Files that changed behind a server's back, found by comparing two scans of the project.
//!
//! A formatter, a generator or a shell edit causes such a change. Pure: the walk that makes a [`Scan`] lives in obd, which owns the file system. [`Watch`] holds the last scan of
//! one server's project and says when the next one is due.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

/// What a scan saw of one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    /// Modification time, nanoseconds since the epoch.
    pub modified_nanos: u64,
    /// Size in bytes.
    pub bytes: u64,
}

/// Every watched file of a project and what it looked like.
pub type Scan = BTreeMap<PathBuf, Stamp>;

/// The files that are new, gone or different in `after`, in path order.
#[must_use]
pub fn changes(before: &Scan, after: &Scan) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = after
        .iter()
        .filter(|(path, stamp)| before.get(*path) != Some(stamp))
        .map(|(path, _)| path.clone())
        .collect();

    paths.extend(
        before
            .keys()
            .filter(|path| !after.contains_key(*path))
            .cloned(),
    );
    paths.sort();

    paths
}

/// The last scan of one project and when it was taken.
#[derive(Debug, Clone, Default)]
pub struct Watch {
    seen: Option<(Duration, Scan)>,
}

impl Watch {
    /// Whether a scan is due at `now`: none was taken yet, or `interval` has passed. A zero interval is never due.
    #[must_use]
    pub fn due(&self, now: Duration, interval: Duration) -> bool {
        !interval.is_zero()
            && self
                .seen
                .as_ref()
                .is_none_or(|(at, _)| now.saturating_sub(*at) >= interval)
    }

    /// Take `scan` as the latest and return what changed since the one before. The first scan is the baseline: nothing changed.
    pub fn fold(&mut self, now: Duration, scan: Scan) -> Vec<PathBuf> {
        let changed = self
            .seen
            .as_ref()
            .map_or_else(Vec::new, |(_, before)| changes(before, &scan));

        self.seen = Some((now, scan));

        changed
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn scan(files: &[(&str, u64, u64)]) -> Scan {
        files
            .iter()
            .map(|(path, modified_nanos, bytes)| {
                (
                    PathBuf::from(path),
                    Stamp {
                        modified_nanos: *modified_nanos,
                        bytes: *bytes,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn a_new_gone_or_different_file_is_a_change() {
        let before = scan(&[
            ("/a/keep.rs", 1, 10),
            ("/a/edit.rs", 1, 10),
            ("/a/gone.rs", 1, 1),
        ]);
        let after = scan(&[
            ("/a/keep.rs", 1, 10),
            ("/a/edit.rs", 2, 10),
            ("/a/new.rs", 5, 3),
        ]);

        assert_eq!(
            changes(&before, &after),
            [
                PathBuf::from("/a/edit.rs"),
                PathBuf::from("/a/gone.rs"),
                PathBuf::from("/a/new.rs")
            ]
        );
        assert_eq!(changes(&after, &after), Vec::<PathBuf>::new());
    }

    #[test]
    fn the_first_scan_is_a_baseline_and_the_next_reports_the_difference() {
        let mut watch = Watch::default();
        let second = Duration::from_secs(1);

        assert_eq!(
            watch.fold(second, scan(&[("/a/x.rs", 1, 1)])),
            Vec::<PathBuf>::new()
        );
        assert_eq!(
            watch.fold(second * 3, scan(&[("/a/x.rs", 2, 1)])),
            [PathBuf::from("/a/x.rs")]
        );
    }

    #[test]
    fn a_scan_is_due_once_per_interval_and_never_at_zero() {
        let mut watch = Watch::default();
        let second = Duration::from_secs(1);

        assert!(watch.due(Duration::ZERO, second * 2));
        watch.fold(second * 10, Scan::new());

        assert!(!watch.due(second * 11, second * 2));
        assert!(watch.due(second * 12, second * 2));
        assert!(!watch.due(second * 99, Duration::ZERO));
        assert!(!Watch::default().due(second, Duration::ZERO));
    }
}
