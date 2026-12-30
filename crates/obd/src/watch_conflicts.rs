//! Which files a watched PR's base merge conflicts in, read from the bare clone: GitHub only says that it conflicts.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

/// How often one ref is fetched.
const FETCH_EVERY_MS: u64 = 300_000;

/// When each ref was last fetched and whether that worked, by `(clone, ref)`.
#[derive(Debug, Default)]
pub(crate) struct Fetched(Mutex<BTreeMap<(String, String), (u64, bool)>>);

impl Fetched {
    /// Whether `spec` of `clone` is current: fetched now when due, else as the last try went.
    fn current(&self, git: Git<'_>, clone: &Path, spec: &str, now: u64) -> bool {
        let key = (clone.to_string_lossy().into_owned(), spec.to_owned());
        let held = self.0.lock().ok().and_then(|held| held.get(&key).copied());
        if let Some((at, ok)) = held
            && now.saturating_sub(at) < FETCH_EVERY_MS
        {
            return ok;
        }
        let (ok, _) = git(clone, &["fetch", "--quiet", "--no-tags", "origin", spec]);
        if let Ok(mut held) = self.0.lock() {
            held.insert(key, (now, ok));
        }

        ok
    }
}

/// Runs one git command in a clone: whether it succeeded, and its output.
pub(crate) type Git<'a> = &'a dyn Fn(&Path, &[&str]) -> (bool, String);

/// The files `head` conflicts in with `origin/<base>`; none when the clone cannot say. Only asked of a PR GitHub calls
/// conflicting, so a clean merge test means the clone is behind and says nothing.
pub(crate) fn conflicting(
    git: Git<'_>,
    fetched: &Fetched,
    (clone, base, head): (&Path, &str, &str),
    now: u64,
) -> Option<Vec<String>> {
    let tracking = format!("refs/remotes/origin/{base}");
    if !fetched.current(git, clone, &format!("+refs/heads/{base}:{tracking}"), now) {
        return None;
    }
    // a head pushed from elsewhere is not in the clone yet
    let commit = format!("{head}^{{commit}}");
    if !git(clone, &["cat-file", "-e", &commit]).0 && !fetched.current(git, clone, head, now) {
        return None;
    }
    let (_, out) = git(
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
    // a conflicted merge prints the tree, then the files
    let files: Vec<String> = out
        .lines()
        .skip(1)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();

    (!files.is_empty()).then_some(files)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[test]
    fn the_base_is_fetched_once_per_window_and_the_conflicting_files_are_read() {
        let calls = RefCell::new(Vec::new());
        let git = |_: &Path, args: &[&str]| {
            calls.borrow_mut().push(args[0].to_owned());
            (args[0] != "merge-tree", "tree\na.rs\nb.rs\n".to_owned())
        };
        let fetched = Fetched::default();
        let read = |now| conflicting(&git, &fetched, (Path::new("/c"), "main", "h1"), now);

        let got = [read(0), read(FETCH_EVERY_MS - 1)];

        let files = Some(vec!["a.rs".to_owned(), "b.rs".to_owned()]);
        assert_eq!(got, [files.clone(), files]);
        assert_eq!(
            *calls.borrow(),
            ["fetch", "cat-file", "merge-tree", "cat-file", "merge-tree"]
        );
    }

    #[rstest]
    #[case::the_fetch_fails("fetch", "tree\na.rs\n")]
    #[case::the_clone_is_behind("", "tree\n")]
    #[case::the_merge_test_fails("merge-tree", "")]
    fn an_unmeasured_conflict_says_nothing(#[case] fails: &str, #[case] out: &str) {
        let git = |_: &Path, args: &[&str]| (args[0] != fails, out.to_owned());
        let at = (Path::new("/c"), "main", "h1");

        let got = conflicting(&git, &Fetched::default(), at, 0);

        assert_eq!(got, None);
    }
}
