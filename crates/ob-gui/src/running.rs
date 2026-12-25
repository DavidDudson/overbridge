use ob_gui_api::{Key, KeyOutcome, Modifiers};
use ob_gui_views::FetchError;
use ob_proto::gui::{AppRow, Apps};

use crate::apps_menu::{self, Row};
use crate::status_bar;

pub(crate) const NO_APPS: &str = "No repo has apps to run.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) app: Row,
    pub(crate) owner: String,
    pub(crate) goes_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Intent {
    Open(String),
    Toggle(Box<Row>),
    GoTo(String),
}

fn printable(text: &str) -> String {
    text.chars()
        .filter(|ch| *ch == '\n' || !ch.is_control())
        .collect()
}

fn entry(app: &AppRow, rows: &[AppRow]) -> Entry {
    let main = app.workspace.starts_with('@');
    let many_repos = rows
        .iter()
        .any(|other| other.workspace == app.workspace && other.repo != app.repo);
    let mut row = apps_menu::row(app, many_repos && !main);
    row.label = printable(&row.label);

    Entry {
        app: row,
        owner: printable(&if main {
            format!("{} · {}", app.owner, app.repo)
        } else {
            app.owner.clone()
        }),
        goes_to: (!main).then(|| app.workspace.clone()),
    }
}

#[derive(Debug, Default)]
pub(crate) struct Running {
    apps: Option<Apps>,
    unreadable: bool,
    selected: Option<(String, String, String)>,
    failure: Option<String>,
}

impl Running {
    pub(crate) fn apply(&mut self, body: &Result<String, FetchError>) -> bool {
        let read = body
            .as_ref()
            .ok()
            .and_then(|text| serde_json::from_str::<Apps>(text).ok());
        let Some(apps) = read else {
            return !std::mem::replace(&mut self.unreadable, true);
        };
        let changed = self.unreadable || self.apps.as_ref() != Some(&apps);
        self.apps = Some(apps);
        self.unreadable = false;

        changed
    }

    pub(crate) fn entries(&self) -> Vec<Entry> {
        let Some(apps) = &self.apps else {
            return Vec::new();
        };
        let mut entries: Vec<Entry> = apps.rows.iter().map(|app| entry(app, &apps.rows)).collect();
        entries.sort_by_key(|entry| !entry.app.on);

        entries
    }

    pub(crate) fn count(&self) -> Option<usize> {
        self.apps.as_ref().map(status_bar::running_count)
    }

    pub(crate) fn note(&self) -> Option<&'static str> {
        match &self.apps {
            _ if self.unreadable => Some(apps_menu::UNREADABLE),
            None => Some(apps_menu::READING),
            Some(apps) => apps.rows.is_empty().then_some(NO_APPS),
        }
    }

    pub(crate) fn problems(&self) -> Vec<String> {
        self.apps
            .iter()
            .flat_map(|apps| &apps.problems)
            .map(|problem| {
                printable(&format!(
                    "{} · {}: {}",
                    problem.owner, problem.repo, problem.reason
                ))
            })
            .collect()
    }

    pub(crate) fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub(crate) fn failed(&mut self, row: &Row, said: &str) {
        self.failure = Some(printable(&format!(
            "{} {} failed: {}",
            row.toggle.label(),
            row.label,
            said.trim_end()
        )));
    }

    pub(crate) fn opened(&mut self) {
        self.failure = None;
    }

    pub(crate) fn pressed(&mut self, row: &Row) {
        self.failure = None;
        self.select(row);
    }

    pub(crate) fn cursor(&self) -> Option<usize> {
        self.position(&self.entries())
    }

    fn position(&self, entries: &[Entry]) -> Option<usize> {
        let Some((workspace, repo, id)) = &self.selected else {
            return (!entries.is_empty()).then_some(0);
        };
        let wanted = (workspace.as_str(), repo.as_str(), id.as_str());

        entries.iter().position(|entry| entry.app.key() == wanted)
    }

    fn select(&mut self, row: &Row) {
        let (workspace, repo, id) = row.key();
        self.selected = Some((workspace.to_owned(), repo.to_owned(), id.to_owned()));
    }

    pub(crate) fn key(&mut self, key: &Key) -> (KeyOutcome, Option<Intent>) {
        if key.modifiers != Modifiers::NONE {
            return (KeyOutcome::Ignored, None);
        }
        let entries = self.entries();
        let at = self.position(&entries);
        let current = at.and_then(|at| entries.get(at));
        let intent = match key.name.as_str() {
            "j" | "down" => {
                let next = at.map_or(0, |at| at.saturating_add(1));
                if let Some(entry) = entries.get(next) {
                    self.select(&entry.app);
                }
                None
            }
            "k" | "up" => {
                let previous = at.map_or(0, |at| at.saturating_sub(1));
                if let Some(entry) = entries.get(previous) {
                    self.select(&entry.app);
                }
                None
            }
            "enter" => current
                .and_then(|entry| entry.app.url.clone())
                .map(Intent::Open),
            "s" => current.filter(|entry| !entry.app.blocked).map(|entry| {
                self.select(&entry.app);
                Intent::Toggle(Box::new(entry.app.clone()))
            }),
            "g" => current
                .and_then(|entry| entry.goes_to.clone())
                .map(Intent::GoTo),
            _ => return (KeyOutcome::Ignored, None),
        };

        (KeyOutcome::Consumed, intent)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const APPS: &str = include_str!("../../../proto/fixtures/gui/gui-apps.full.json");

    fn loaded() -> Running {
        let mut running = Running::default();
        running.apply(&Ok(APPS.to_owned()));
        running
    }

    fn press(running: &mut Running, name: &str) -> Option<Intent> {
        running
            .key(&Key {
                name: name.to_owned(),
                modifiers: Modifiers::NONE,
            })
            .1
    }

    fn under_cursor(running: &Running) -> (String, String) {
        let at = running.cursor().expect("a selection");
        let entry = running.entries().swap_remove(at);

        (entry.owner, entry.app.label)
    }

    #[test]
    fn running_apps_come_first_and_only_workspaces_can_be_gone_to() {
        let shown: Vec<_> = loaded()
            .entries()
            .into_iter()
            .map(|entry| (entry.owner, entry.app.label, entry.app.state, entry.goes_to))
            .collect();
        let shown: Vec<_> = shown
            .iter()
            .map(|(owner, label, state, to)| {
                (owner.as_str(), label.as_str(), *state, to.as_deref())
            })
            .collect();

        assert_eq!(
            shown,
            [
                ("w1", "Site", "running", Some("w1")),
                ("w1", "Docs", "starting", Some("w1")),
                ("review-7", "Docs", "running", Some("review-7")),
                ("w1", "worker", "exited", Some("w1")),
                ("w1", "Preview", "needs a feature branch", Some("w1")),
                ("main · web", "Site", "stopped", None),
            ]
        );
        assert_eq!(loaded().count(), Some(2));
    }

    #[test]
    fn a_key_acts_on_the_app_under_the_cursor() {
        let mut running = loaded();

        assert_eq!(
            press(&mut running, "enter"),
            Some(Intent::Open("http://localhost:3000/".to_owned()))
        );
        assert_eq!(
            press(&mut running, "g"),
            Some(Intent::GoTo("w1".to_owned()))
        );
        let Some(Intent::Toggle(row)) = press(&mut running, "s") else {
            panic!("s toggles");
        };
        assert_eq!(row.call().action, "app-stop");

        for _ in 0..4 {
            press(&mut running, "j");
        }
        assert_eq!(under_cursor(&running).1, "Preview");
        assert_eq!(press(&mut running, "s"), None);
        assert_eq!(press(&mut running, "enter"), None);

        press(&mut running, "j");
        assert_eq!(press(&mut running, "g"), None);
    }

    #[test]
    fn the_cursor_stays_on_its_app_when_a_read_moves_it() {
        let mut running = loaded();
        for _ in 0..3 {
            press(&mut running, "j");
        }

        let started = APPS.replace("\"exited\"", "\"running\"");
        assert!(running.apply(&Ok(started)));

        assert_eq!(
            under_cursor(&running),
            ("w1".to_owned(), "worker".to_owned())
        );
        assert_eq!(running.cursor(), Some(2));
    }

    #[test]
    fn no_row_is_acted_on_once_the_selected_app_has_left_the_list() {
        let mut running = loaded();
        for _ in 0..3 {
            press(&mut running, "j");
        }

        let gone = APPS.replace("\"id\": \"worker\"", "\"id\": \"other\"");
        assert!(running.apply(&Ok(gone)));

        assert_eq!(running.cursor(), None);
        assert_eq!(press(&mut running, "s"), None);
        press(&mut running, "j");
        assert_eq!(running.cursor(), Some(0));
    }

    #[test]
    fn a_failure_says_what_the_command_said_until_the_next_press() {
        let mut running = loaded();
        let row = running.entries().swap_remove(3).app;

        running.failed(&row, "port 3000 is taken\n\u{1b}[31mby node\n");

        assert_eq!(
            running.failure(),
            Some("Start worker failed: port 3000 is taken\n[31mby node")
        );
        running.pressed(&row);
        assert_eq!(running.failure(), None);
        assert_eq!(under_cursor(&running).1, "worker");
    }

    #[test]
    fn it_says_reading_then_unreadable_and_keeps_the_last_rows() {
        let down = Err(FetchError::Unavailable("404".to_owned()));
        let mut running = Running::default();
        assert_eq!(running.note(), Some("Reading the apps…"));

        assert!(running.apply(&Ok(APPS.to_owned())));
        assert_eq!(running.note(), None);
        assert!(running.apply(&down));

        assert_eq!(running.note(), Some("Cannot read the apps."));
        assert_eq!(running.entries().len(), 6);
    }
}
