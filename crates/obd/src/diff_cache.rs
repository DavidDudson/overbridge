//! The notes of the last repo diffs read, so an unchanged diff is not analysed again.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use ob_config_run::diff_settings::Settings;
use ob_proto::gui::DiffNotes;

/// Repo diffs held, the most recently read first.
const HELD: usize = 8;

/// What the notes are read from. The diff's `index` lines name the content of both sides.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Source<'a> {
    pub(crate) dir: &'a Path,
    pub(crate) diff: &'a str,
    pub(crate) settings: &'a Settings,
}

/// Length and write time of each worktree file the diff names, `None` where there is none.
type Stamps = Vec<Option<(u64, SystemTime)>>;

fn stamps(source: Source<'_>) -> Stamps {
    ob_diff::parse_diff(source.diff)
        .unwrap_or_default()
        .into_iter()
        .map(|file| {
            let found = std::fs::symlink_metadata(source.dir.join(file.path)).ok()?;
            Some((found.len(), found.modified().ok()?))
        })
        .collect()
}

#[derive(Debug)]
struct Entry {
    dir: PathBuf,
    diff: String,
    settings: Settings,
    stamps: Stamps,
    notes: DiffNotes,
}

impl Entry {
    fn is_of(&self, source: Source<'_>, stamps: &Stamps) -> bool {
        self.dir == source.dir
            && self.settings == *source.settings
            && self.stamps == *stamps
            && self.diff == source.diff
    }
}

#[derive(Debug, Default)]
pub(crate) struct NotesCache(Mutex<VecDeque<Entry>>);

impl NotesCache {
    /// The held notes of `source`, else those of `build`, kept when it says they are whole.
    pub(crate) fn notes(
        &self,
        source: Source<'_>,
        build: impl FnOnce() -> (Option<DiffNotes>, bool),
    ) -> Option<DiffNotes> {
        // Taken before the build reads the worktree, so a write during it misses next time.
        let stamps = stamps(source);
        if let Some(notes) = self.held(source, &stamps) {
            return Some(notes);
        }
        // Built outside the lock: another workspace's read does not wait for it.
        let (notes, whole) = build();
        if whole && let Some(notes) = &notes {
            self.keep(source, stamps, notes.clone());
        }
        notes
    }

    fn keep(&self, source: Source<'_>, stamps: Stamps, notes: DiffNotes) {
        let entry = Entry {
            dir: source.dir.to_path_buf(),
            diff: source.diff.to_owned(),
            settings: source.settings.clone(),
            stamps,
            notes,
        };
        if let Ok(mut entries) = self.0.lock() {
            entries.push_front(entry);
            entries.truncate(HELD);
        }
    }

    fn held(&self, source: Source<'_>, stamps: &Stamps) -> Option<DiffNotes> {
        let mut entries = self.0.lock().ok()?;
        let at = entries
            .iter()
            .position(|entry| entry.is_of(source, stamps))?;
        let entry = entries.remove(at)?;
        let notes = entry.notes.clone();
        entries.push_front(entry);
        drop(entries);
        Some(notes)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::diff_notes::notes_of;

    #[test]
    fn notes_are_built_again_after_a_write_to_a_file_of_the_diff() {
        let dir = tempfile::tempdir().expect("dir");
        let cache = NotesCache::default();
        let settings = Settings::defaults();
        let source = Source {
            dir: dir.path(),
            diff: "diff --git a/a b.rs b/a b.rs\n--- a/a b.rs\t\n+++ b/a b.rs\t\n@@ -1 +1 @@\n-x\n+y\n",
            settings: &settings,
        };
        let mut builds = 0;
        // (text written before the read, builds so far)
        for (text, want) in [("one", 1), ("", 1), ("three", 2)] {
            if !text.is_empty() {
                std::fs::write(dir.path().join("a b.rs"), text).expect("write");
            }
            cache.notes(source, || {
                builds += 1;
                (notes_of("", settings.clone()), true)
            });
            assert_eq!(builds, want, "{text}");
        }
    }

    #[test]
    fn notes_are_built_again_only_for_another_diff_or_a_part_read() {
        let cache = NotesCache::default();
        let settings = Settings::defaults();
        let mut builds = 0;
        // (diff, whether the build was whole, builds so far)
        let reads = [
            ("a", true, 1),
            ("a", true, 1),
            ("b", false, 2),
            ("b", true, 3),
            ("b", true, 3),
            ("a", true, 3),
        ];
        for (diff, whole, want) in reads {
            let source = Source {
                dir: Path::new("repo"),
                diff,
                settings: &settings,
            };
            cache.notes(source, || {
                builds += 1;
                let notes = notes_of("", settings.clone());
                (notes, whole)
            });
            assert_eq!(builds, want, "{diff}");
        }
    }
}
