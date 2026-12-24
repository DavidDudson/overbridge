//! The file list of the diff column: a header per repo and a row per file, in diff order.

use ob_diff::{FileDiff, FileStatus, LineKind};

/// One repo's part of the diff shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoSection {
    /// The repo folder.
    pub name: String,
    /// Why the repo could not be read.
    pub error: Option<String>,
    /// How many of the diff's files are this repo's; repos hold consecutive files, in section order.
    pub files: usize,
}

/// A row of the file list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRow {
    /// A repo header.
    Repo {
        /// The repo folder.
        name: String,
        /// How many files changed.
        files: usize,
        /// The first line of why the repo could not be read.
        error: Option<String>,
    },
    /// A changed file.
    File {
        /// The file's number in the diff.
        file: usize,
        /// `A`, `D`, `M` or `R`.
        status: char,
        /// The path in its repo.
        path: String,
        /// Lines added.
        added: usize,
        /// Lines removed.
        removed: usize,
    },
}

const fn letter(status: FileStatus) -> char {
    match status {
        FileStatus::Added => 'A',
        FileStatus::Deleted => 'D',
        FileStatus::Modified => 'M',
        FileStatus::Renamed => 'R',
    }
}

fn file_row(number: usize, file: &FileDiff) -> ListRow {
    let count = |kind| {
        file.hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.kind == kind)
            .count()
    };
    ListRow::File {
        file: number,
        status: letter(file.status),
        path: file.path.clone(),
        added: count(LineKind::Added),
        removed: count(LineKind::Removed),
    }
}

/// A git message cut to its first line, with nothing a terminal would act on.
fn first_line(error: &str) -> String {
    error
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|one| !one.is_control())
        .collect()
}

/// The rows for `files` under `repos`. A repo with no file or a failed read still has its header.
#[must_use]
pub fn list_rows(files: &[FileDiff], repos: &[RepoSection]) -> Vec<ListRow> {
    let mut numbered = files.iter().enumerate();
    let mut rows = Vec::new();
    for repo in repos {
        rows.push(ListRow::Repo {
            name: repo.name.clone(),
            files: repo.files,
            error: repo.error.as_deref().map(first_line),
        });
        rows.extend(
            numbered
                .by_ref()
                .take(repo.files)
                .map(|(number, file)| file_row(number, file)),
        );
    }
    rows.extend(numbered.map(|(number, file)| file_row(number, file)));
    rows
}

/// The repo that holds file number `file`.
#[must_use]
pub fn repo_of(repos: &[RepoSection], file: usize) -> Option<&RepoSection> {
    let mut end = 0_usize;
    repos.iter().find(|repo| {
        end = end.saturating_add(repo.files);
        file < end
    })
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    fn repo(name: &str, error: Option<&str>, files: usize) -> RepoSection {
        RepoSection {
            name: name.to_owned(),
            error: error.map(str::to_owned),
            files,
        }
    }

    #[test]
    fn every_repo_has_a_header_over_its_own_files_with_status_and_counts() {
        let files = parse_diff(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1,2 @@\n-x\n+y\n+z\n\
             diff --git a/b.rs b/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/b.rs\n@@ -0,0 +1 @@\n+n\n",
        )
        .unwrap_or_default();
        let repos = [
            repo("app", None, 1),
            repo("broken", Some("fatal: bad\nhint"), 0),
            repo("lib", None, 1),
        ];

        let rows = list_rows(&files, &repos);

        let header = |name: &str, files, error: Option<&str>| ListRow::Repo {
            name: name.to_owned(),
            files,
            error: error.map(str::to_owned),
        };
        let file = |file, status, path: &str, added, removed| ListRow::File {
            file,
            status,
            path: path.to_owned(),
            added,
            removed,
        };
        assert_eq!(
            rows,
            [
                header("app", 1, None),
                file(0, 'M', "a.rs", 2, 1),
                header("broken", 0, Some("fatal: bad")),
                header("lib", 1, None),
                file(1, 'A', "b.rs", 1, 0),
            ]
        );
        assert_eq!(
            [0, 1, 2].map(|at| repo_of(&repos, at).map(|repo| repo.name.as_str())),
            [Some("app"), Some("lib"), None]
        );
    }
}
