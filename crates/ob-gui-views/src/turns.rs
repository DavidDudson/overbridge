//! A workspace's turns as a collapsible tree (turn, repo, file), newest first.
//!
//! `ob_proto::gui::Turns` has no tool calls or checks; do not invent them here.

use std::collections::BTreeSet;

use ob_proto::gui::{Turn, TurnFile, Turns};

/// Turns the user shut, by start time, for one workspace. Every other turn is open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shut {
    ws: String,
    turns: BTreeSet<u64>,
}

impl Shut {
    /// Toggling in another workspace forgets the shut turns of the last one.
    pub fn toggle(&mut self, ws: &str, at: u64) {
        if self.ws != ws {
            ws.clone_into(&mut self.ws);
            self.turns.clear();
        }
        if !self.turns.remove(&at) {
            self.turns.insert(at);
        }
    }

    /// `at` is the turn start.
    #[must_use]
    pub fn is_open(&self, ws: &str, at: u64) -> bool {
        self.ws != ws || !self.turns.contains(&at)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row<'model> {
    Turn {
        turn: &'model Turn,
        /// First prompt line without control characters, or a placeholder.
        prompt: String,
        /// None while it runs.
        took_ms: Option<u64>,
        /// Over every file.
        added: u64,
        /// Over every file.
        deleted: u64,
        open: bool,
    },
    Repo {
        repo: &'model str,
        added: u64,
        deleted: u64,
    },
    File {
        turn: &'model Turn,
        file: &'model TurnFile,
    },
}

/// For the diff pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDiff<'model> {
    pub ws: &'model str,
    pub repo: &'model str,
    /// Relative to the repo.
    pub path: &'model str,
    /// Turn start, which names the change.
    pub turn_at: u64,
}

/// None for a turn or repo row.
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

/// Turns newest first, open ones followed by repos and files.
#[must_use]
pub fn tree<'model>(model: &'model Turns, shut: &Shut) -> Vec<Row<'model>> {
    let mut out = Vec::new();
    for turn in model.turns.iter().rev() {
        let (added, deleted) = totals(turn.files.iter());
        let is_open = shut.is_open(&model.ws, turn.at);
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
            context_window: None,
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
    fn a_shut_tree_lists_turns_newest_first_with_totals_and_a_placeholder_prompt() {
        let model = model();
        let mut shut = Shut::default();
        shut.toggle("ws1", 1000);
        shut.toggle("ws1", 9000);

        let got: Vec<(String, Option<u64>, u64, u64, bool)> = tree(&model, &shut)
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
    fn a_turn_nobody_shut_shows_its_repos_in_name_order_with_their_files_and_totals() {
        let model = model();

        let shape: Vec<String> = tree(&model, &Shut::default())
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
    fn toggling_shuts_a_turn_and_only_a_file_row_opens_a_diff() {
        let model = model();
        let mut shut = Shut::default();
        let rows = tree(&model, &shut);
        shut.toggle("ws1", 1000);

        assert_eq!(tree(&model, &shut).len(), 2);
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
    fn another_workspace_starts_with_every_turn_open() {
        let mut shut = Shut::default();
        shut.toggle("ws1", 1000);

        assert_eq!(
            (shut.is_open("ws1", 1000), shut.is_open("ws2", 1000)),
            (false, true)
        );
        shut.toggle("ws2", 2000);
        assert_eq!(
            (shut.is_open("ws1", 1000), shut.is_open("ws2", 2000)),
            (true, false)
        );
    }

    #[test]
    fn the_recorded_turns_fixture_builds_a_tree() {
        let text = include_str!("../../../proto/fixtures/gui/gui-turns.full.json");
        let model: Turns = serde_json::from_str(text).expect("fixture parses");

        let rows = tree(&model, &Shut::default());
        let turns = rows
            .iter()
            .filter(|row| matches!(row, Row::Turn { open: true, .. }));

        assert_eq!(turns.count(), model.turns.len());
    }
}
