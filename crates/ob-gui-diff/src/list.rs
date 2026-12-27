use ob_diff::{FileDiff, FileStatus, LineKind};
use ob_gui_api::Token;
use ob_proto::gui::FileIndex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrHead {
    pub order: Option<u32>,
    pub number: u64,
    pub ci: Option<(String, Token)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoSection {
    pub name: String,
    /// Why the repo could not be read.
    pub error: Option<String>,
    /// Repos hold consecutive files, in section order.
    pub files: usize,
    pub head: Option<PrHead>,
    /// The files with staged changes; absent when the diff does not say.
    pub index: Option<Vec<FileIndex>>,
}

#[must_use]
pub fn head_parts(name: &str, head: Option<&PrHead>) -> Vec<(Token, String)> {
    let order = head.and_then(|head| head.order);
    let number = head.map(|head| (Token::InkMuted, format!("#{}", head.number)));
    let ci = head.and_then(|head| head.ci.as_ref());
    order
        .map(|order| (Token::InkMuted, order.to_string()))
        .into_iter()
        .chain([(Token::InkBright, name.to_owned())])
        .chain(number)
        .chain(ci.map(|(text, token)| (*token, text.clone())))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRow {
    Repo {
        name: String,
        files: usize,
        /// First line only.
        error: Option<String>,
        head: Option<PrHead>,
    },
    File {
        /// The file's number in the diff.
        file: usize,
        /// `A`, `D`, `M` or `R`.
        status: char,
        /// In its repo.
        path: String,
        added: usize,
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

/// First line only, with nothing a terminal would act on.
fn first_line(error: &str) -> String {
    error
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|one| !one.is_control())
        .collect()
}

/// A repo with no file or a failed read still has its header.
#[must_use]
pub fn list_rows(files: &[FileDiff], repos: &[RepoSection]) -> Vec<ListRow> {
    let mut numbered = files.iter().enumerate();
    let mut rows = Vec::new();
    for repo in repos {
        rows.push(ListRow::Repo {
            name: repo.name.clone(),
            files: repo.files,
            error: repo.error.as_deref().map(first_line),
            head: repo.head.clone(),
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
            head: None,
            index: None,
        }
    }

    #[test]
    fn a_pr_header_reads_order_repo_number_then_ci() {
        let head = PrHead {
            order: Some(2),
            number: 7,
            ci: Some(("CI passed".to_owned(), Token::StatusDone)),
        };
        let bare = PrHead {
            order: None,
            number: 7,
            ci: None,
        };

        assert_eq!(
            head_parts("acme/app", Some(&head)),
            [
                (Token::InkMuted, "2".to_owned()),
                (Token::InkBright, "acme/app".to_owned()),
                (Token::InkMuted, "#7".to_owned()),
                (Token::StatusDone, "CI passed".to_owned()),
            ]
        );
        assert_eq!(
            head_parts("acme/app", Some(&bare)),
            [
                (Token::InkBright, "acme/app".to_owned()),
                (Token::InkMuted, "#7".to_owned()),
            ]
        );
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
            head: None,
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
