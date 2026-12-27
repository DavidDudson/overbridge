//! Hunk patches for `git apply` (stage, unstage, revert). obd applies them (`diff.patch`); this only builds the text.

use ob_diff::{FileDiff, FileStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchAction {
    /// Working-tree hunk into the index.
    Stage,
    /// Staged hunk out of the index.
    Unstage,
    /// Undoes a working-tree hunk in the files.
    Revert,
}

/// Why a hunk has no patch, worded for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchRefusal {
    Binary,
    Renamed,
    NoHunk,
    Altered,
}

impl PatchRefusal {
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::Binary => "A binary file cannot be patched by hunk",
            Self::Renamed => "A renamed file cannot be patched by hunk",
            Self::NoHunk => "Move to a changed hunk to stage or revert",
            Self::Altered => "This hunk has characters the view replaces: use git for it",
        }
    }
}

impl std::fmt::Display for PatchRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for PatchRefusal {}

/// `None` when [`patch_or_reason`] refuses.
#[must_use]
pub fn hunk_patch(file: &FileDiff, hunk: usize) -> Option<String> {
    patch_or_reason(file, hunk).ok()
}

/// Refuses a binary file, a missing hunk, a rename (paths differ, so one hunk would not apply as a rename) and a hunk whose text the parser altered, which would write U+FFFD into the file.
pub(crate) fn patch_or_reason(file: &FileDiff, hunk: usize) -> Result<String, PatchRefusal> {
    if file.binary {
        return Err(PatchRefusal::Binary);
    }
    if file.status == FileStatus::Renamed {
        return Err(PatchRefusal::Renamed);
    }
    let body = file.hunks.get(hunk).ok_or(PatchRefusal::NoHunk)?;
    let altered = |text: &str| text.contains(char::REPLACEMENT_CHARACTER);
    if altered(&file.path)
        || altered(&file.old_path)
        || body.lines.iter().any(|line| altered(&line.text))
    {
        return Err(PatchRefusal::Altered);
    }
    let (old, new) = match file.status {
        FileStatus::Added => ("/dev/null".to_owned(), format!("b/{}", file.path)),
        FileStatus::Deleted => (format!("a/{}", file.old_path), "/dev/null".to_owned()),
        FileStatus::Modified | FileStatus::Renamed => {
            (format!("a/{}", file.old_path), format!("b/{}", file.path))
        }
    };
    let mode = mode_line(file).map_or_else(String::new, |line| format!("{line}\n"));
    let mut patch = format!(
        "diff --git a/{} b/{}\n{mode}--- {old}\n+++ {new}\n{}\n",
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
        if line.no_newline {
            patch.push_str("\\ No newline at end of file\n");
        }
    }
    Ok(patch)
}

/// Without it `git apply` takes `/dev/null` for a real path when reversing or writing the index. The parser notes only modes other than 100644.
fn mode_line(file: &FileDiff) -> Option<String> {
    let prefix = match file.status {
        FileStatus::Added => "new file mode",
        FileStatus::Deleted => "deleted file mode",
        FileStatus::Modified | FileStatus::Renamed => return None,
    };
    Some(
        file.notes
            .iter()
            .find(|note| note.starts_with(prefix))
            .map_or_else(|| format!("{prefix} 100644"), Clone::clone),
    )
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
            Some(
                "diff --git a/n.rs b/n.rs\nnew file mode 100644\n--- /dev/null\n+++ b/n.rs\n@@ -0,0 +1,2 @@\n+a\n+b\n"
            )
        );
        assert_eq!(
            patch_of(deleted, 0).as_deref(),
            Some(
                "diff --git a/d.rs b/d.rs\ndeleted file mode 100644\n--- a/d.rs\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-a\n-b\n"
            )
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

    #[test]
    fn a_hunk_the_parser_altered_has_no_patch() {
        let diff = "diff --git a/m.rs b/m.rs
--- a/m.rs
+++ b/m.rs
@@ -1 +1 @@
-x
+y\u{200b}
";

        assert_eq!(patch_of(diff, 0), None);
    }
}
