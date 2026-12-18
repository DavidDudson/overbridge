//! One hunk as a patch `git apply` takes, for stage, unstage and revert. Running git is the caller's: this module
//! only builds the text and names the arguments.

use ob_diff::{FileDiff, FileStatus};

/// What applying a hunk does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchAction {
    /// Adds the hunk of the working-tree diff to the index.
    Stage,
    /// Takes the hunk of the staged diff out of the index.
    Unstage,
    /// Undoes the hunk of the working-tree diff in the files.
    Revert,
}

impl PatchAction {
    /// The arguments of `git apply` that do it, with the patch on stdin.
    #[must_use]
    pub const fn git_args(self) -> &'static [&'static str] {
        match self {
            Self::Stage => &["apply", "--cached", "--recount", "-"],
            Self::Unstage => &["apply", "--cached", "--reverse", "--recount", "-"],
            Self::Revert => &["apply", "--reverse", "--recount", "-"],
        }
    }
}

/// A patch of hunk `hunk` of `file` alone. `None` for a binary file, a rename (its paths differ, so one hunk
/// alone would not apply as a rename) and a hunk that is not there.
///
/// The parser drops the "\ No newline at end of
/// file" marker, so a hunk that touches a last line without a newline makes `git apply` refuse the patch: nothing is
/// changed.
#[must_use]
pub fn hunk_patch(file: &FileDiff, hunk: usize) -> Option<String> {
    if file.binary || file.status == FileStatus::Renamed {
        return None;
    }
    let body = file.hunks.get(hunk)?;
    let (old, new) = match file.status {
        FileStatus::Added => ("/dev/null".to_owned(), format!("b/{}", file.path)),
        FileStatus::Deleted => (format!("a/{}", file.old_path), "/dev/null".to_owned()),
        FileStatus::Modified | FileStatus::Renamed => {
            (format!("a/{}", file.old_path), format!("b/{}", file.path))
        }
    };
    let mut patch = format!(
        "diff --git a/{} b/{}\n--- {old}\n+++ {new}\n{}\n",
        file.old_path, file.path, body.header
    );
    for line in &body.lines {
        patch.push(match line.kind {
            ob_diff::LineKind::Context => ' ',
            ob_diff::LineKind::Removed => '-',
            ob_diff::LineKind::Added => '+',
        });
        patch.push_str(&line.text);
        patch.push('\n');
    }
    Some(patch)
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    fn patch_of(diff: &str, hunk: usize) -> Option<String> {
        let files = parse_diff(diff).unwrap_or_default();
        assert_eq!(files.len(), 1, "fixture parses to one file");
        hunk_patch(files.first()?, hunk)
    }

    #[test]
    fn added_and_deleted_files_use_dev_null() {
        let added = "diff --git a/n.rs b/n.rs
new file mode 100644
--- /dev/null
+++ b/n.rs
@@ -0,0 +1,2 @@
+a
+b
";
        let deleted = "diff --git a/d.rs b/d.rs
deleted file mode 100644
--- a/d.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-a
-b
";
        assert_eq!(
            patch_of(added, 0).as_deref(),
            Some("diff --git a/n.rs b/n.rs\n--- /dev/null\n+++ b/n.rs\n@@ -0,0 +1,2 @@\n+a\n+b\n")
        );
        assert_eq!(
            patch_of(deleted, 0).as_deref(),
            Some("diff --git a/d.rs b/d.rs\n--- a/d.rs\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-a\n-b\n")
        );
    }

    #[test]
    fn renames_binaries_and_missing_hunks_have_no_patch() {
        let renamed = "diff --git a/old.rs b/new.rs
similarity index 90%
rename from old.rs
rename to new.rs
--- a/old.rs
+++ b/new.rs
@@ -1 +1 @@
-x
+y
";
        let binary = "diff --git a/i.png b/i.png
index 1..2 100644
Binary files a/i.png and b/i.png differ
";
        let modified = "diff --git a/m.rs b/m.rs
--- a/m.rs
+++ b/m.rs
@@ -1 +1 @@
-x
+y
";
        assert_eq!(patch_of(renamed, 0), None);
        assert_eq!(patch_of(binary, 0), None);
        assert_eq!(patch_of(modified, 1), None);
        assert!(patch_of(modified, 0).is_some());
    }
}
