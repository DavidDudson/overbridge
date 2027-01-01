//! The item list of one repo's diff: reads both sides of each file `ob-items` knows and maps what it says to the wire.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use ob_config_run::diff_settings::Settings;
use ob_diff::{DiffLine, FileDiff, FileStatus, LineKind, MAX_WHOLE_BYTES};
use ob_items::{Change, Edit, FileText, Item, Kind, Status};
use ob_proto::gui::{DiffNotes, FileNote, ItemNote, ItemSpan, ItemStatus, SourceNote};
use ob_syntax::Language;
use ob_units::Bytes;
use ob_worktree::Git;

use crate::diff_matters::{blocks_of, item_rule};
use crate::diff_verdicts::key_hunk;
use crate::providers::{COLOURED, LANGUAGES};

/// Whether the window colours this file, so it needs its text.
fn is_coloured(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        COLOURED
            .iter()
            .copied()
            .flatten()
            .any(|known| known.contains(&extension))
    })
}

/// Over this many files of a known language, no lists.
const MAX_FILES: usize = 100;

/// The two blob ids of an `index` line; absent for a side the file lacks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Blobs {
    old: Option<String>,
    new: Option<String>,
}

/// Both sides of one file of the diff; neither for a file of another language.
type Sides = (Option<String>, Option<String>);

/// Text sent for one repo's diff, over all its files; a file that would pass it is focused by context lines alone.
const MAX_SOURCE: usize = 1024 * 1024;

/// Fills the item lists, hunk names and new-side texts of `notes`, which were read from `diff` in the worktree `dir`.
/// False when the blobs could not be read, so the notes lack what a later read would fill.
pub(crate) fn add_items(
    (dir, diff, settings): (&Path, &str, &Settings),
    notes: &mut DiffNotes,
    git: &impl Git,
) -> bool {
    let Ok(files) = ob_diff::parse_diff(diff) else {
        return true;
    };
    let blobs = blobs_of(diff);
    let ids = wanted(&files, &blobs);
    let read = git.blobs(dir, &ids);
    let whole = read.is_ok();
    // A failed batch is read one blob at a time, so one bad object costs only its own file.
    let texts = read.unwrap_or_else(|_| {
        let one = |id: &&str| git.run(dir, &["cat-file", "blob", id], "").ok();
        ids.iter().map(one).collect()
    });
    let held: Held<'_> = ids
        .iter()
        .zip(texts)
        .filter_map(|(id, text)| Some((*id, text?)))
        .collect();
    let room = fill_items((dir, settings), &files, &blobs, &mut notes.files, &held);
    fill_text((dir, &held), &files, &blobs, &mut notes.files, room);
    whole
}

/// The text of each blob the lists and the texts read.
type Held<'a> = HashMap<&'a str, String>;

fn listed(files: &[FileDiff]) -> bool {
    let known = files.iter().filter(|file| language_of(file).is_some());
    known.count() <= MAX_FILES
}

fn colourable(file: &FileDiff) -> bool {
    matches!(file.status, FileStatus::Modified | FileStatus::Renamed)
        && !file.hunks.is_empty()
        && is_coloured(&file.path)
}

/// Every id read below, asked of git at once.
fn wanted<'a>(files: &[FileDiff], blobs: &'a [Blobs]) -> Vec<&'a str> {
    let items = files
        .iter()
        .zip(blobs)
        .filter(|(file, _)| listed(files) && language_of(file).is_some())
        .flat_map(|(_, blobs)| [blobs.old.as_deref(), blobs.new.as_deref()]);
    // Twice the cap: a file the lists gave a source is skipped when the texts are filled.
    let texts = files
        .iter()
        .zip(blobs)
        .filter(|(file, _)| colourable(file))
        .take(MAX_FILES.saturating_mul(2))
        .map(|(_, blobs)| blobs.new.as_deref());
    let ids: BTreeSet<&str> = items.chain(texts).flatten().collect();
    ids.into_iter().collect()
}

/// The room left of [`MAX_SOURCE`].
fn fill_items(
    (dir, settings): (&Path, &Settings),
    files: &[FileDiff],
    blobs: &[Blobs],
    notes: &mut [FileNote],
    held: &Held<'_>,
) -> usize {
    if !listed(files) {
        return MAX_SOURCE;
    }
    let texts: Vec<Sides> = files
        .iter()
        .zip(blobs)
        .map(|(file, blobs)| {
            if language_of(file).is_none() {
                return (None, None);
            }
            let old = blobs.old.as_deref().and_then(|id| held.get(id).cloned());
            (old, new_side(dir, file, blobs, held))
        })
        .collect();
    fill(files, &texts, notes, settings)
}

/// A worktree diff names a blob git has not stored: the file itself is that side.
fn new_side(dir: &Path, file: &FileDiff, blobs: &Blobs, held: &Held<'_>) -> Option<String> {
    blobs
        .new
        .as_deref()
        .and_then(|id| held.get(id).cloned().or_else(|| worktree(dir, &file.path)))
}

/// The new side of each other file the GUI colours. An added file is whole in its diff, and a removed line draws no
/// syntax colour, so neither side of those is sent.
fn fill_text(
    (dir, held): (&Path, &Held<'_>),
    files: &[FileDiff],
    blobs: &[Blobs],
    notes: &mut [FileNote],
    room: usize,
) {
    files
        .iter()
        .zip(blobs)
        .zip(notes)
        .filter(|((file, _), note)| {
            colourable(file) && note.source.is_none() && note.path == file.path
        })
        .take(MAX_FILES)
        .fold(room, |room, ((file, blobs), note)| {
            let Some(text) = new_side(dir, file, blobs, held)
                .filter(|text| text.len() <= room.min(MAX_WHOLE_BYTES))
            else {
                return room;
            };
            note.text = text.lines().map(str::to_owned).collect();
            room.saturating_sub(text.len())
        });
}

fn language_of(file: &FileDiff) -> Option<&'static Language> {
    LANGUAGES.for_path(&file.path)
}

/// Not through a link, which could name a file outside the repo.
fn worktree(dir: &Path, path: &str) -> Option<String> {
    let path = dir.join(path);
    let found = std::fs::symlink_metadata(&path).ok()?;
    if !found.is_file() || Bytes::from(found.len()) > ob_items::default_limit() {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// One per file of the diff, in order.
fn blobs_of(diff: &str) -> Vec<Blobs> {
    let mut files: Vec<Blobs> = Vec::new();
    let mut in_header = false;
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            files.push(Blobs::default());
            in_header = true;
        } else if line.starts_with("@@") {
            in_header = false;
        } else if let Some(ids) = line.strip_prefix("index ").filter(|_| in_header)
            && let Some(last) = files.last_mut()
            && let Some((old, rest)) = ids.split_once("..")
        {
            let new = rest.split(' ').next().unwrap_or_default();
            let named = |id: &str| (!id.bytes().all(|byte| byte == b'0')).then(|| id.to_owned());
            *last = Blobs {
                old: named(old),
                new: named(new),
            };
        }
    }
    files
}

/// A file with a side that could not be read gets no list.
fn read_whole(file: &FileDiff, (old, new): &Sides) -> bool {
    language_of(file).is_some()
        && (old.is_some() || file.status == FileStatus::Added)
        && (new.is_some() || file.status == FileStatus::Deleted)
}

fn fill(files: &[FileDiff], texts: &[Sides], notes: &mut [FileNote], settings: &Settings) -> usize {
    let read: Vec<(usize, FileText<'_>)> = files
        .iter()
        .zip(texts)
        .enumerate()
        .filter(|(_, (file, sides))| read_whole(file, sides))
        .map(|(at, (file, (old, new)))| {
            let text = FileText {
                old_path: &file.old_path,
                new_path: &file.path,
                old: old.as_deref(),
                new: new.as_deref(),
            };
            (at, text)
        })
        .collect();
    let limit = ob_items::default_limit();
    let sides: Vec<FileText<'_>> = read.iter().map(|(_, text)| *text).collect();
    let lists = ob_items::changes(LANGUAGES, &sides, limit);
    let mut room = MAX_SOURCE;
    for ((at, text), list) in read.iter().zip(lists) {
        let (Some(found), Some(file), Some(note)) = (list, files.get(*at), notes.get_mut(*at))
        else {
            continue;
        };
        if note.path != file.path {
            continue;
        }
        note.items = found.changes.iter().filter_map(item_note).collect();
        note.source = text
            .new
            .and_then(|new| source_note(file, new, &found.new, room));
        room = room.saturating_sub(
            note.source
                .as_ref()
                .map_or(0, |_| text.new.map_or(0, str::len)),
        );
        let enclosing = |lines: &[DiffLine]| {
            let (old, line) = first_change(lines)?;
            let (path, items) = if old {
                (text.old_path, &found.old)
            } else {
                (text.new_path, &found.new)
            };
            ob_items::enclosing(items, line).map(|item| full_name(path, item))
        };
        for (hunk, said) in file.hunks.iter().zip(&mut note.hunks) {
            said.item = enclosing(&hunk.lines);
            key_hunk(&file.path, &hunk.lines, said, enclosing);
        }
        judge_items(
            file,
            note,
            &found.changes,
            [text.old_path, text.new_path],
            settings,
        );
    }
    room
}

/// Adds the item rules to each block no path rule judged; nothing when the blocks do not line up.
fn judge_items(
    file: &FileDiff,
    note: &mut FileNote,
    changes: &[Change],
    sides: [&str; 2],
    settings: &Settings,
) {
    for (hunk, said) in file.hunks.iter().zip(&mut note.hunks) {
        let blocks = blocks_of(hunk);
        if blocks.len() != said.blocks.len() {
            continue;
        }
        for (lines, block) in blocks.iter().zip(&mut said.blocks) {
            if block.judged.is_none() {
                block.judged = item_rule(lines, changes, sides, settings);
            }
        }
    }
}

/// Only for a file both sides have: an added or removed one is whole in its diff.
fn source_note(file: &FileDiff, new: &str, items: &[Item], room: usize) -> Option<SourceNote> {
    if !matches!(file.status, FileStatus::Modified | FileStatus::Renamed) || new.len() > room {
        return None;
    }
    Some(SourceNote {
        lines: new.lines().map(str::to_owned).collect(),
        items: items.iter().map(item_span).collect(),
    })
}

fn item_span(item: &Item) -> ItemSpan {
    let number = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
    ItemSpan {
        start: number(*item.lines.start()),
        header: number(item.header),
        end: number(*item.lines.end()),
        container: matches!(item.kind, Kind::Impl | Kind::Class | Kind::Trait),
    }
}

/// The first added line of a hunk's first change block, else its first removed one; `true` for the old side.
fn first_change(lines: &[DiffLine]) -> Option<(bool, usize)> {
    let block = || {
        lines
            .iter()
            .skip_while(|line| line.kind == LineKind::Context)
            .take_while(|line| line.kind != LineKind::Context)
    };
    let first = |kind| block().find(|line| line.kind == kind);
    first(LineKind::Added)
        .map(|line| (false, line.no))
        .or_else(|| first(LineKind::Removed).map(|line| (true, line.no)))
}

fn full_name(path: &str, item: &Item) -> String {
    if item.container.is_empty() {
        return item.name.clone();
    }
    let joint = LANGUAGES
        .for_path(path)
        .map_or(".", |language| language.items.joint);
    format!(
        "{}{joint}{}",
        item.container.replace("::", joint),
        item.name
    )
}

fn item_note(change: &Change) -> Option<ItemNote> {
    let side = change.new.as_ref().or(change.old.as_ref())?;
    let name = full_name(&side.path, &side.item);
    let before = change.old.as_ref();
    let old_name = before.map(|old| full_name(&old.path, &old.item));
    let from = match change.status {
        Status::Renamed => old_name,
        Status::Moved => before
            .filter(|old| old.path != side.path)
            .map(|old| old.path.clone())
            .or(old_name),
        Status::Added | Status::Removed | Status::Changed => None,
    };
    let line = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
    Some(ItemNote {
        status: match change.status {
            Status::Added => ItemStatus::Added,
            Status::Removed => ItemStatus::Removed,
            Status::Changed => ItemStatus::Changed,
            Status::Renamed => ItemStatus::Renamed,
            Status::Moved => ItemStatus::Moved,
        },
        name,
        from,
        signature: change.edit == Some(Edit::Signature),
        guess: change.guess,
        start: line(*side.item.lines.start()),
        end: line(*side.item.lines.end()),
    })
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use ob_worktree::Failure;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::diff_notes::notes_of;

    /// Answers `cat-file blob <id>` from a table, in place of a repository.
    struct Blobbed(&'static [(&'static str, &'static str)]);

    impl Git for Blobbed {
        fn run(&self, _dir: &Path, args: &[&str], _input: &str) -> Result<String, Failure> {
            self.0
                .iter()
                .find(|(id, _)| args.get(2) == Some(id))
                .map(|(_, text)| (*text).to_owned())
                .ok_or_else(|| Failure::new("no blob"))
        }
    }

    /// One whose batch read fails, leaving the blob-by-blob reads.
    struct NoBatch(Blobbed);

    impl Git for NoBatch {
        fn run(&self, dir: &Path, args: &[&str], input: &str) -> Result<String, Failure> {
            self.0.run(dir, args, input)
        }

        fn blobs(&self, _dir: &Path, _ids: &[&str]) -> Result<Vec<Option<String>>, Failure> {
            Err(Failure::new("batch failed"))
        }
    }

    /// Answers only a batch read, and keeps the ids of each one.
    #[derive(Default)]
    struct Batches(std::sync::Mutex<Vec<Vec<String>>>);

    impl Git for Batches {
        fn run(&self, _dir: &Path, _args: &[&str], _input: &str) -> Result<String, Failure> {
            Err(Failure::new("one git process per blob"))
        }

        fn blobs(&self, _dir: &Path, ids: &[&str]) -> Result<Vec<Option<String>>, Failure> {
            let mut asked: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
            asked.sort();
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(asked);
            Ok(vec![None; ids.len()])
        }
    }

    #[test]
    fn every_blob_of_a_diff_is_read_in_one_batch() {
        let diff = "diff --git a/a.rs b/a.rs
index 1111111..2222222 100644
--- a/a.rs
+++ b/a.rs
@@ -1 +1 @@
-a = 1
+a = 2
diff --git a/b.rs b/b.rs
index 3333333..4444444 100644
--- a/b.rs
+++ b/b.rs
@@ -1 +1 @@
-b = 1
+b = 2
";
        let dir = tempfile::tempdir().expect("dir");
        let mut notes = notes_of(diff, &Settings::defaults()).expect("notes");
        let git = Batches::default();

        add_items((dir.path(), diff, &Settings::defaults()), &mut notes, &git);

        assert_eq!(
            git.0.into_inner().expect("lock"),
            [["1111111", "2222222", "3333333", "4444444"]]
        );
    }

    #[test]
    fn a_failed_batch_still_reads_each_blob_and_counts_as_a_part_read() {
        let diff = "diff --git a/a.toml b/a.toml
index 1111111..2222222 100644
--- a/a.toml
+++ b/a.toml
@@ -1 +1 @@
-a = 1
+a = 2
";
        let dir = tempfile::tempdir().expect("dir");
        let mut notes = notes_of(diff, &Settings::defaults()).expect("notes");

        let whole = add_items(
            (dir.path(), diff, &Settings::defaults()),
            &mut notes,
            &NoBatch(Blobbed(&[("2222222", "a = 2\n")])),
        );

        let text = notes.files.first().map(|file| file.text.clone());
        assert_eq!((whole, text), (false, Some(vec!["a = 2".to_owned()])));
    }

    #[test]
    fn a_new_item_and_a_changed_signature_mark_their_blocks_but_not_a_body_edit() {
        let diff = "diff --git a/a.rs b/a.rs
index 1111111..2222222 100644
--- a/a.rs
+++ b/a.rs
@@ -1 +1 @@
-fn one(a: u8) {
+fn one(a: u16) {
@@ -3 +3 @@
-    two(1);
+    two(2);
@@ -5,0 +6 @@
+fn added() {}
";
        let dir = tempfile::tempdir().expect("dir");
        let mut notes = notes_of(diff, &Settings::defaults()).expect("notes");
        let git = Blobbed(&[
            (
                "1111111",
                "fn one(a: u8) {\n    let b = a;\n    two(1);\n}\n\n",
            ),
            (
                "2222222",
                "fn one(a: u16) {\n    let b = a;\n    two(2);\n}\n\nfn added() {}\n",
            ),
        ]);

        add_items((dir.path(), diff, &Settings::defaults()), &mut notes, &git);

        let rules: Vec<Option<String>> = notes
            .files
            .into_iter()
            .flat_map(|file| file.hunks)
            .flat_map(|hunk| hunk.blocks)
            .map(|block| block.judged.map(|judged| judged.rule))
            .collect();
        assert_eq!(
            rules,
            [
                Some("signature".to_owned()),
                None,
                Some("new-item".to_owned())
            ]
        );
    }

    /// A file's entries and the name of each of its hunks.
    type Said<'a> = (
        Vec<(ItemStatus, &'a str, Option<&'a str>)>,
        Vec<Option<&'a str>>,
    );

    #[test]
    fn a_coloured_file_without_items_gets_its_new_text() {
        let diff = "diff --git a/a.toml b/a.toml
index 1111111..2222222 100644
--- a/a.toml
+++ b/a.toml
@@ -2 +2 @@
-a = 1
+a = 2
diff --git a/b.txt b/b.txt
index 1111111..2222222 100644
--- a/b.txt
+++ b/b.txt
@@ -2 +2 @@
-a = 1
+a = 2
";
        let dir = tempfile::tempdir().expect("dir");
        let mut notes = notes_of(diff, &Settings::defaults()).expect("notes");

        add_items(
            (dir.path(), diff, &Settings::defaults()),
            &mut notes,
            &Blobbed(&[("2222222", "[t]\na = 2\n")]),
        );

        let text: Vec<&[String]> = notes
            .files
            .iter()
            .map(|file| file.text.as_slice())
            .collect();
        assert_eq!(text, [&["[t]".to_owned(), "a = 2".to_owned()][..], &[][..]]);
    }

    #[test]
    fn a_hunk_is_looked_up_by_its_first_change_block() {
        let hunk = |body: &str| {
            let text = format!("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n{body}");
            parse_diff(&text)
                .unwrap_or_default()
                .first()
                .and_then(|file| file.hunks.first())
                .and_then(|hunk| first_change(&hunk.lines))
        };

        assert_eq!(
            (
                hunk("@@ -1,3 +1,3 @@\n-a\n x\n+b\n"),
                hunk("@@ -1,2 +1,2 @@\n-a\n+b\n x\n"),
            ),
            (Some((true, 1)), Some((false, 1)))
        );
    }

    const DIFF: &str = "diff --git a/a.rs b/a.rs
index 1111111..2222222 100644
--- a/a.rs
+++ b/a.rs
@@ -1 +1 @@
-fn old_name() { one(); two(); three(); }
+fn new_name() { one(); two(); three(); }
diff --git a/b.ts b/b.ts
index 3333333..4444444 100644
--- a/b.ts
+++ b/b.ts
@@ -1,3 +1,4 @@
 class View {
   render() {}
+  close() {}
 }
diff --git a/c.md b/c.md
index 5555555..6666666 100644
--- a/c.md
+++ b/c.md
@@ -1 +1 @@
-a
+b
";

    const BLOBS: &[(&str, &str)] = &[
        ("1111111", "fn old_name() { one(); two(); three(); }\n"),
        ("3333333", "class View {\n  render() {}\n}\n"),
        ("4444444", "class View {\n  render() {}\n  close() {}\n}\n"),
    ];

    #[test]
    fn rust_and_typescript_get_lists_and_hunk_names_and_other_files_none() {
        let dir = tempfile::tempdir().expect("dir");
        // The new side of `a.rs` is not a stored blob, as in a worktree diff.
        std::fs::write(
            dir.path().join("a.rs"),
            "fn new_name() { one(); two(); three(); }\n",
        )
        .expect("write");
        let mut notes = notes_of(DIFF, &Settings::defaults()).expect("notes");

        add_items(
            (dir.path(), DIFF, &Settings::defaults()),
            &mut notes,
            &Blobbed(BLOBS),
        );

        // The new side and its items go with a changed file; a class only holds its methods.
        let source = notes.files.get(1).and_then(|file| file.source.as_ref());
        assert_eq!(
            source.map(|source| {
                (
                    source.lines.len(),
                    source
                        .items
                        .iter()
                        .map(|item| (item.start, item.end, item.container))
                        .collect::<Vec<_>>(),
                )
            }),
            Some((4, vec![(1, 4, true), (2, 2, false), (3, 3, false)]))
        );

        let got: Vec<Said<'_>> = notes
            .files
            .iter()
            .map(|file| {
                let items = file.items.iter();
                (
                    items
                        .map(|item| (item.status, item.name.as_str(), item.from.as_deref()))
                        .collect(),
                    file.hunks.iter().map(|hunk| hunk.item.as_deref()).collect(),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    vec![(ItemStatus::Renamed, "new_name", Some("old_name"))],
                    vec![Some("new_name")]
                ),
                (
                    vec![(ItemStatus::Added, "View.close", None)],
                    vec![Some("View.close")]
                ),
                (Vec::new(), vec![None]),
            ]
        );
    }
}
