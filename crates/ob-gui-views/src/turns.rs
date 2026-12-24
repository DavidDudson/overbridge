//! The turns pane: a workspace's turns as a tree (turn, repo, file) that opens and closes, newest turn first.
//!
//! The model is `ob_proto::gui::Turns`: per turn the time, the first line of the prompt and the files it changed. That
//! is all the tree shows; tool calls and checks are not in the model and are not invented here.

use std::collections::BTreeSet;

use ob_proto::gui::{Turn, TurnFile, Turns};

/// Which turns of one workspace are open, by their start time. Another workspace starts with none open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Open {
    ws: String,
    turns: BTreeSet<u64>,
}

impl Open {
    /// Opens a closed turn of `ws` and closes an open one. A turn of another workspace than the last forgets the
    /// last one's open turns.
    pub fn toggle(&mut self, ws: &str, at: u64) {
        if self.ws != ws {
            ws.clone_into(&mut self.ws);
            self.turns.clear();
        }
        if !self.turns.remove(&at) {
            self.turns.insert(at);
        }
    }

    /// Whether the turn of `ws` that started at `at` is open.
    #[must_use]
    pub fn is_open(&self, ws: &str, at: u64) -> bool {
        self.ws == ws && self.turns.contains(&at)
    }
}

/// One visible row of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row<'model> {
    /// A turn: its first prompt line and what it changed in all.
    Turn {
        /// The turn.
        turn: &'model Turn,
        /// The prompt's first line without control characters, or a placeholder.
        prompt: String,
        /// Whole milliseconds it ran; none while it runs.
        took_ms: Option<u64>,
        /// Lines added over every file.
        added: u64,
        /// Lines deleted over every file.
        deleted: u64,
        /// Whether its files show.
        open: bool,
    },
    /// A repo of an open turn.
    Repo {
        /// The repo.
        repo: &'model str,
        /// Lines added in it.
        added: u64,
        /// Lines deleted in it.
        deleted: u64,
    },
    /// A file of an open turn.
    File {
        /// The turn it belongs to.
        turn: &'model Turn,
        /// The file.
        file: &'model TurnFile,
    },
}

/// What the shell hands to the diff pane to show one turn's change to a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDiff<'model> {
    /// The workspace.
    pub ws: &'model str,
    /// The repo.
    pub repo: &'model str,
    /// The file, relative to the repo.
    pub path: &'model str,
    /// The start of the turn, which names the change.
    pub turn_at: u64,
}

/// The diff to open for a file row; none for a turn or repo row.
#[must_use]
pub fn open_diff<'model>(model: &'model Turns, row: &Row<'model>) -> Option<OpenDiff<'model>> {
    match row {
        Row::File { turn, file } => Some(OpenDiff {
            ws: &model.ws,
            repo: &file.repo,
            path: &file.path,
            turn_at: turn.at,
        }),
        Row::Turn { .. } | Row::Repo { .. } => None,
    }
}

fn first_line(prompt: Option<&str>) -> String {
    let line: String = prompt
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|ch| !ch.is_control())
        .collect();

    if line.is_empty() {
        "(no prompt)".to_owned()
    } else {
        line
    }
}

fn totals<'model>(files: impl Iterator<Item = &'model TurnFile>) -> (u64, u64) {
    files.fold((0, 0), |(added, deleted), file| {
        (
            added.saturating_add(file.added),
            deleted.saturating_add(file.deleted),
        )
    })
}

/// The visible rows: turns newest first, each followed by its repos and files when open.
#[must_use]
pub fn tree<'model>(model: &'model Turns, open: &Open) -> Vec<Row<'model>> {
    let mut out = Vec::new();
    for turn in model.turns.iter().rev() {
        let (added, deleted) = totals(turn.files.iter());
        let is_open = open.is_open(&model.ws, turn.at);
        out.push(Row::Turn {
            turn,
            prompt: first_line(turn.prompt.as_deref()),
            took_ms: turn.ended_at.map(|end| end.saturating_sub(turn.at)),
            added,
            deleted,
            open: is_open,
        });
        if !is_open {
            continue;
        }

        let mut repos: Vec<&str> = turn.files.iter().map(|file| file.repo.as_str()).collect();
        repos.sort_unstable();
        repos.dedup();
        for repo in repos {
            let (repo_added, repo_deleted) =
                totals(turn.files.iter().filter(|file| file.repo == repo));
            out.push(Row::Repo {
                repo,
                added: repo_added,
                deleted: repo_deleted,
            });
            out.extend(
                turn.files
                    .iter()
                    .filter(|file| file.repo == repo)
                    .map(|file| Row::File { turn, file }),
            );
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn file(repo: &str, path: &str, added: u64, deleted: u64) -> TurnFile {
        TurnFile {
            repo: repo.to_owned(),
            path: path.to_owned(),
            added,
            deleted,
        }
    }

    fn model() -> Turns {
        Turns {
            ws: "ws1".to_owned(),
            turns: vec![
                Turn {
                    at: 1000,
                    ended_at: Some(4500),
                    prompt: Some("first\nsecond line".to_owned()),
                    files: vec![
                        file("b", "x.rs", 3, 1),
                        file("a", "y.rs", 2, 0),
                        file("b", "z.rs", 1, 1),
                    ],
                    running: false,
                    category: None,
                    tools: vec![],
                    checks: None,
                    context_added: None,
                    context_after: None,
                },
                Turn {
                    at: 9000,
                    ended_at: None,
                    prompt: None,
                    files: vec![],
                    running: true,
                    category: None,
                    tools: vec![],
                    checks: None,
                    context_added: None,
                    context_after: None,
                },
            ],
            categories: vec![],
        }
    }

    #[test]
    fn a_closed_tree_lists_turns_newest_first_with_totals_and_a_placeholder_prompt() {
        let model = model();

        let got: Vec<(String, Option<u64>, u64, u64, bool)> = tree(&model, &Open::default())
            .into_iter()
            .filter_map(|row| match row {
                Row::Turn {
                    prompt,
                    took_ms,
                    added,
                    deleted,
                    open,
                    ..
                } => Some((prompt, took_ms, added, deleted, open)),
                Row::Repo { .. } | Row::File { .. } => None,
            })
            .collect();

        assert_eq!(
            got,
            [
                ("(no prompt)".to_owned(), None, 0, 0, false),
                ("first".to_owned(), Some(3500), 6, 2, false),
            ]
        );
    }

    #[test]
    fn an_open_turn_shows_its_repos_in_name_order_with_their_files_and_totals() {
        let model = model();
        let mut open = Open::default();
        open.toggle("ws1", 1000);

        let shape: Vec<String> = tree(&model, &open)
            .iter()
            .skip(1)
            .map(|row| match row {
                Row::Turn { .. } => "turn".to_owned(),
                Row::Repo {
                    repo,
                    added,
                    deleted,
                } => format!("repo {repo} +{added} -{deleted}"),
                Row::File { file, .. } => format!("file {}", file.path),
            })
            .collect();

        assert_eq!(
            shape,
            [
                "turn",
                "repo a +2 -0",
                "file y.rs",
                "repo b +4 -2",
                "file x.rs",
                "file z.rs"
            ]
        );
    }

    #[test]
    fn toggling_twice_closes_again_and_only_a_file_row_opens_a_diff() {
        let model = model();
        let mut open = Open::default();
        open.toggle("ws1", 1000);
        let rows = tree(&model, &open);
        open.toggle("ws1", 1000);

        assert_eq!(tree(&model, &open).len(), 2);
        assert_eq!(open_diff(&model, &rows[0]), None);
        assert_eq!(
            open_diff(&model, &rows[3]),
            Some(OpenDiff {
                ws: "ws1",
                repo: "a",
                path: "y.rs",
                turn_at: 1000
            })
        );
    }

    #[test]
    fn another_workspace_starts_with_nothing_open() {
        let mut open = Open::default();
        open.toggle("ws1", 1000);

        assert_eq!(
            (open.is_open("ws1", 1000), open.is_open("ws2", 1000)),
            (true, false)
        );
        open.toggle("ws2", 2000);
        assert_eq!(
            (open.is_open("ws1", 1000), open.is_open("ws2", 2000)),
            (false, true)
        );
    }

    #[test]
    fn the_recorded_turns_fixture_builds_a_tree() {
        let text = include_str!("../../../proto/fixtures/gui/gui-turns.full.json");
        let model: Turns = serde_json::from_str(text).expect("fixture parses");

        assert_eq!(tree(&model, &Open::default()).len(), model.turns.len());
    }
}
