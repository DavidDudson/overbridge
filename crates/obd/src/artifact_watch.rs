//! Which folders the GUI watch follows for artifacts, and what a write in one means.
//!
//! The folders are those the artifact scan reads. One that does not exist yet is waited for in its
//! nearest existing parent.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// What a watched folder is watched for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Watch {
    /// It holds artifacts of the workspace.
    Files(String),
    /// A folder on the way to one of the workspace's artifact folders may appear in it.
    Child(OsString),
}

/// What a write asks of the watch.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub(crate) keys: Vec<String>,
    /// The folders to watch may have changed.
    pub(crate) rescan: bool,
}

pub(crate) type Folders = BTreeMap<PathBuf, Vec<Watch>>;

/// The keys of the views that list `ws`'s artifacts.
pub(crate) fn keys_of(ws: &str) -> Vec<String> {
    vec![format!("artifacts:{ws}"), "artifacts".to_owned()]
}

/// The folders to watch for the `(workspace, folder)` pairs the scan reads.
pub(crate) fn plan(read: Vec<(String, PathBuf)>, exists: &dyn Fn(&Path) -> bool) -> Folders {
    let mut folders = Folders::new();

    for (ws, dir) in read {
        let (at, watch) = if exists(&dir) {
            (dir, Watch::Files(ws))
        } else {
            let Some((parent, child)) = dir
                .ancestors()
                .zip(dir.ancestors().skip(1))
                .find(|(_, parent)| exists(parent))
                .and_then(|(child, parent)| Some((parent.to_path_buf(), child.file_name()?)))
            else {
                continue;
            };
            (parent, Watch::Child(child.to_owned()))
        };
        let watches = folders.entry(at).or_default();
        if !watches.contains(&watch) {
            watches.push(watch);
        }
    }

    folders
}

/// The folders to watch under `root` now.
pub(crate) fn folders(root: &Path) -> Folders {
    plan(ob_artifacts::artifact_folders(root), &Path::is_dir)
}

/// The keys of the workspaces whose watched artifact folders came or went between `old` and
/// `new`: what was written before a folder was watched sends no event.
pub(crate) fn moved(old: &Folders, new: &Folders) -> Vec<String> {
    fn files(folders: &Folders) -> BTreeSet<(&Path, &str)> {
        folders
            .iter()
            .flat_map(|(dir, watches)| {
                watches.iter().filter_map(move |watch| match watch {
                    Watch::Files(ws) => Some((dir.as_path(), ws.as_str())),
                    Watch::Child(_) => None,
                })
            })
            .collect()
    }

    files(old)
        .symmetric_difference(&files(new))
        .map(|(_, ws)| *ws)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .flat_map(keys_of)
        .collect()
}

fn read_by_the_scan(name: &str) -> bool {
    matches!(name, "aggregate.json" | "plan.json" | "receipts.json")
        || Path::new(name)
            .extension()
            .is_some_and(|found| found == "md" || found == "txt" || found == "jsonl")
}

/// What the write of `name`, a folder when `is_dir`, means to a folder's watches.
pub(crate) fn outcome(watches: &[Watch], name: &str, is_dir: bool) -> Outcome {
    watches
        .iter()
        .fold(Outcome::default(), |mut outcome, watch| {
            match watch {
                Watch::Files(ws) if is_dir || read_by_the_scan(name) => {
                    outcome.keys.extend(keys_of(ws));
                    outcome.rescan |= is_dir;
                }
                Watch::Child(child) if child.as_os_str() == name => outcome.rescan = true,
                Watch::Files(_) | Watch::Child(_) => {}
            }

            outcome
        })
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[test]
    fn a_missing_folder_is_waited_for_in_its_nearest_parent() {
        let read = vec![
            ("w1".to_owned(), PathBuf::from("/r/w1/.overbridge/handoffs")),
            ("w1".to_owned(), PathBuf::from("/r/meta/tmp/w1")),
        ];
        let there = [Path::new("/r/w1"), Path::new("/r/meta/tmp/w1")];
        let folders = plan(read, &|path| there.contains(&path));

        assert_eq!(
            folders.into_iter().collect::<Vec<_>>(),
            [
                (
                    PathBuf::from("/r/meta/tmp/w1"),
                    vec![Watch::Files("w1".to_owned())]
                ),
                (
                    PathBuf::from("/r/w1"),
                    vec![Watch::Child(".overbridge".into())]
                ),
            ]
        );
    }

    #[test]
    fn a_folder_that_comes_or_goes_publishes_its_workspace() {
        let folder = |dir: &str, watch| (PathBuf::from(dir), vec![watch]);
        let old = Folders::from([
            folder("/r/a", Watch::Files("w1".to_owned())),
            folder("/r/b", Watch::Files("w2".to_owned())),
        ]);
        let new = Folders::from([
            folder("/r/b", Watch::Files("w2".to_owned())),
            folder("/r/c", Watch::Child("x".into())),
        ]);

        assert_eq!(moved(&old, &new), ["artifacts:w1", "artifacts"]);
        assert_eq!(moved(&new, &old), ["artifacts:w1", "artifacts"]);
        assert_eq!(moved(&old, &old), Vec::<String>::new());
    }

    #[rstest]
    #[case::a_note("plan.md", false, true, false)]
    #[case::a_review("aggregate.json", false, true, false)]
    #[case::a_receipts_manifest("receipts.json", false, true, false)]
    #[case::a_build_file("cc0x1.o", false, false, false)]
    #[case::a_new_run("run-1", true, true, true)]
    #[case::the_awaited(".overbridge", true, true, true)]
    fn a_write_publishes_only_for_what_the_scan_reads(
        #[case] name: &str,
        #[case] is_dir: bool,
        #[case] publishes: bool,
        #[case] rescans: bool,
    ) {
        let watches = [
            Watch::Files("w1".to_owned()),
            Watch::Child(".overbridge".into()),
        ];
        let found = outcome(&watches, name, is_dir);

        assert_eq!(!found.keys.is_empty(), publishes);
        assert_eq!(found.rescan, rescans);
    }
}
