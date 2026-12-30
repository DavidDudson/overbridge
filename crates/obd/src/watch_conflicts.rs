//! Which files a watched PR's base merge conflicts in, read from the bare clone: GitHub only says that it conflicts.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

/// How often one base branch is fetched.
const FETCH_EVERY_MS: u64 = 300_000;

/// When each clone's base was last fetched, by `(clone, base)`.
#[derive(Debug, Default)]
pub(crate) struct Fetched(Mutex<BTreeMap<(String, String), u64>>);

impl Fetched {
    /// Whether `base` of `clone` is due a fetch at `now`, and if so, note it.
    fn claim(&self, clone: &Path, base: &str, now: u64) -> bool {
        let key = (clone.to_string_lossy().into_owned(), base.to_owned());
        let Ok(mut held) = self.0.lock() else {
            return false;
        };
        let due = held
            .get(&key)
            .is_none_or(|&at| now.saturating_sub(at) >= FETCH_EVERY_MS);
        if due {
            held.insert(key, now);
        }

        due
    }
}

/// Runs one git command in a clone: whether it succeeded, and its output.
pub(crate) type Git<'a> = &'a dyn Fn(&Path, &[&str]) -> (bool, String);

/// The files `head` conflicts in with `origin/<base>`; none when the clone cannot say.
pub(crate) fn conflicting(
    git: Git<'_>,
    fetched: &Fetched,
    (clone, base, head): (&Path, &str, &str),
    now: u64,
) -> Option<Vec<String>> {
    let tracking = format!("refs/remotes/origin/{base}");
    if fetched.claim(clone, base, now) {
        let spec = format!("+refs/heads/{base}:{tracking}");
        let (ok, _) = git(clone, &["fetch", "--quiet", "--no-tags", "origin", &spec]);
        if !ok {
            return None;
        }
    }
    let (merged, out) = git(
        clone,
        &[
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            &tracking,
            head,
        ],
    );
    // a conflicted merge prints the tree, then the files; a failure prints neither
    let files: Vec<String> = out
        .lines()
        .skip(1)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();

    (merged || !files.is_empty()).then_some(files)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_base_is_fetched_once_per_window_and_the_conflicting_files_are_read() {
        let calls = RefCell::new(Vec::new());
        let git = |_: &Path, args: &[&str]| {
            calls.borrow_mut().push(args[0].to_owned());
            (args[0] == "fetch", "tree\na.rs\nb.rs\n".to_owned())
        };
        let fetched = Fetched::default();
        let read = |now| {
            conflicting(&git, &fetched, (Path::new("/c"), "main", "h1"), now)
        };

        let got = [read(0), read(FETCH_EVERY_MS - 1)];

        let files = Some(vec!["a.rs".to_owned(), "b.rs".to_owned()]);
        assert_eq!(got, [files.clone(), files]);
        assert_eq!(*calls.borrow(), ["fetch", "merge-tree", "merge-tree"]);
    }

    #[test]
    fn a_failed_merge_test_says_nothing() {
        let git = |_: &Path, args: &[&str]| (args[0] == "fetch", String::new());

        let got = conflicting(&git, &Fetched::default(), (Path::new("/c"), "main", "h1"), 0);

        assert_eq!(got, None);
    }
}
