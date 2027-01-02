use std::path::PathBuf;

use ob_action::Action;
use ob_gui_api::control_ids::{APPS_START, APPS_STOP, ControlId};
use ob_gui_views::{ActionCall, FetchError, ViewKey};
use ob_proto::gui::perf::{ProcKind, Procs};
use ob_proto::gui::{AppRow, Apps, CheckoutBrowser, RunStatus};
use serde_json::Value;

pub(crate) const NOTHING: &str = "No apps in this repo";
pub(crate) const READING: &str = "Reading the apps…";
pub(crate) const UNREADABLE: &str = "Cannot read apps";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Toggle {
    Start,
    Stop,
}

impl Toggle {
    pub(crate) const fn control(self) -> ControlId {
        match self {
            Self::Start => APPS_START,
            Self::Stop => APPS_STOP,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Stop => "Stop",
        }
    }

    const fn action(self) -> Action {
        match self {
            Self::Start => Action::AppStart,
            Self::Stop => Action::AppStop,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) label: String,
    pub(crate) port: Option<u16>,
    pub(crate) state: &'static str,
    pub(crate) on: bool,
    pub(crate) url: Option<String>,
    pub(crate) toggle: Toggle,
    pub(crate) blocked: bool,
    pub(crate) log: PathBuf,
    pub(crate) dir: String,
    pub(crate) restartable: bool,
    workspace: String,
    repo: String,
    id: String,
}

impl Row {
    pub(crate) fn key(&self) -> (&str, &str, &str) {
        (&self.workspace, &self.repo, &self.id)
    }

    pub(crate) fn call(&self) -> ActionCall {
        self.calling(self.toggle.action())
    }

    pub(crate) fn restart_call(&self) -> ActionCall {
        self.calling(Action::AppRestart)
    }

    fn calling(&self, action: Action) -> ActionCall {
        ActionCall {
            action,
            args: [
                ("workspace", &self.workspace),
                ("id", &self.id),
                ("repo", &self.repo),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), Value::from(value.clone())))
            .collect(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Menu {
    pub(crate) rows: Vec<Row>,
    pub(crate) problems: Vec<String>,
}

impl Menu {
    pub(crate) fn running(&self) -> usize {
        self.rows.iter().filter(|row| row.on).count()
    }
}

pub(crate) fn row(app: &AppRow, many_repos: bool) -> Row {
    let (state, on) = match app.status {
        RunStatus::Running => ("running", true),
        RunStatus::Starting => ("starting", true),
        RunStatus::Exited => ("exited", false),
        RunStatus::Stopped => ("stopped", false),
        RunStatus::Unknown => ("unknown", false),
    };
    let blocked = !on && !app.available;

    Row {
        label: if many_repos {
            format!("{}/{}", app.repo, app.label)
        } else {
            app.label.clone()
        },
        port: app.port,
        state: if blocked {
            "needs a feature branch"
        } else {
            state
        },
        on,
        url: app.url.clone().filter(|_| on),
        toggle: if on { Toggle::Stop } else { Toggle::Start },
        blocked,
        log: PathBuf::from(&app.log),
        dir: app.dir.clone(),
        restartable: on && app.available,
        workspace: app.workspace.clone(),
        repo: app.repo.clone(),
        id: app.id.clone(),
    }
}

pub(crate) fn menu(apps: &Apps, ws: &str) -> Menu {
    let mine: Vec<&AppRow> = apps.rows.iter().filter(|app| app.workspace == ws).collect();
    let many_repos = mine
        .first()
        .is_some_and(|first| mine.iter().any(|app| app.repo != first.repo));

    Menu {
        rows: mine.iter().map(|app| row(app, many_repos)).collect(),
        problems: apps
            .problems
            .iter()
            .filter(|problem| problem.workspace == ws)
            .map(|problem| format!("{}: {}", problem.repo, problem.reason))
            .collect(),
    }
}

pub(crate) fn uses(procs: &Procs, ws: &str) -> Option<String> {
    procs.at?;
    let Some(group) = procs
        .groups
        .iter()
        .find(|group| group.kind == ProcKind::Workspace && group.name == ws)
    else {
        return Some("No processes".to_owned());
    };
    let cpu = group.cpu_pct.get();
    let gigabytes = group.rss_kb.get() / 1024.0 / 1024.0;
    let gpu = group
        .gpu_pct
        .map_or_else(String::new, |share| format!(", {:.0}% GPU", share.get()));
    let noun = if group.procs == 1 {
        "process"
    } else {
        "processes"
    };

    Some(format!(
        "Using {cpu:.0}% CPU{gpu} and {gigabytes:.1} GB, in {} {noun}",
        group.procs
    ))
}

#[derive(Debug, Default)]
pub(crate) struct AppsMenu {
    apps: Option<Apps>,
    procs: Option<Procs>,
    open_for: Option<String>,
    over_button: bool,
    unreadable: bool,
}

impl AppsMenu {
    /// Every workspace's apps; `None` before the first read.
    pub(crate) fn read(&self) -> Option<&[AppRow]> {
        self.apps.as_ref().map(|apps| apps.rows.as_slice())
    }

    pub(crate) fn rows(&self) -> &[AppRow] {
        self.read().unwrap_or_default()
    }

    /// `guard.browser-mcp`: an agent may drive the browser, so it is shared.
    pub(crate) fn browser_drive(&self) -> bool {
        self.apps.as_ref().is_some_and(|apps| apps.browser_drive)
    }

    pub(crate) fn browsers(&self) -> &[CheckoutBrowser] {
        self.apps
            .as_ref()
            .map_or(&[], |apps| apps.browsers.as_slice())
    }

    pub(crate) fn apply(&mut self, key: &ViewKey, body: &Result<String, FetchError>) -> bool {
        let Ok(text) = body else {
            return *key == ViewKey::Apps && !std::mem::replace(&mut self.unreadable, true);
        };
        match key {
            ViewKey::Apps => match serde_json::from_str::<Apps>(text) {
                Ok(apps) => {
                    let changed = self.unreadable || self.apps.as_ref() != Some(&apps);
                    self.apps = Some(apps);
                    self.unreadable = false;
                    self.close_unoffered();
                    changed
                }
                Err(_) => !std::mem::replace(&mut self.unreadable, true),
            },
            ViewKey::Procs => serde_json::from_str::<Procs>(text).is_ok_and(|procs| {
                let open = self.open_for.clone();
                let before = open.as_deref().and_then(|ws| self.uses(ws));
                self.procs = Some(procs);
                before != open.as_deref().and_then(|ws| self.uses(ws))
            }),
            ViewKey::Sidebar
            | ViewKey::Armadas
            | ViewKey::Milestones
            | ViewKey::Repos
            | ViewKey::Departures
            | ViewKey::Labels
            | ViewKey::Agent(_)
            | ViewKey::Top(_)
            | ViewKey::Worklist
            | ViewKey::WorklistScope(_)
            | ViewKey::Automation(_)
            | ViewKey::Releases
            | ViewKey::Settings
            | ViewKey::Bindings
            | ViewKey::Prs(_)
            | ViewKey::Stats
            | ViewKey::Perf(_)
            | ViewKey::Turns(_)
            | ViewKey::Requests
            | ViewKey::Proposals
            | ViewKey::Review
            | ViewKey::Held(_)
            | ViewKey::Diff(_)
            | ViewKey::DiffPanel(_)
            | ViewKey::CheckViews(_)
            | ViewKey::AppsUsage
            | ViewKey::Components
            | ViewKey::Finished
            | ViewKey::FinishedSummary(_)
            | ViewKey::FinishedTurns(_)
            | ViewKey::FinishedTurn(..)
            | ViewKey::FinishedDiff(_)
            | ViewKey::ArmadaSummary(_)
            | ViewKey::Tasks(_)
            | ViewKey::Inbox(_)
            | ViewKey::Feedback(_)
            | ViewKey::WsChecks(_)
            | ViewKey::Checkout(_)
            | ViewKey::Thread
            | ViewKey::Chat(_)
            | ViewKey::Artifacts(_)
            | ViewKey::Artifact(..)
            | ViewKey::Checks => false,
        }
    }

    fn close_unoffered(&mut self) {
        if let Some(ws) = &self.open_for
            && self.refusal(ws, false).is_some()
        {
            self.open_for = None;
        }
    }

    pub(crate) fn toggle(&mut self, ws: &str) -> bool {
        let open = !self.is_open(ws);
        self.open_for = open.then(|| ws.to_owned());
        self.procs = None;

        open
    }

    pub(crate) fn close(&mut self) -> bool {
        self.open_for.take().is_some()
    }

    pub(crate) fn close_for(&mut self, ws: Option<&str>) -> bool {
        let here = ws.is_some_and(|ws| self.is_open(ws));
        self.close();

        here
    }

    pub(crate) fn note(&self, menu: &Menu) -> Option<&'static str> {
        if self.unreadable {
            Some(UNREADABLE)
        } else if self.apps.is_none() {
            Some(READING)
        } else {
            (menu.rows.is_empty() && menu.problems.is_empty()).then_some(NOTHING)
        }
    }

    /// Why Apps has nothing to offer `ws`: none while it has an app, or why apps cannot be read.
    pub(crate) fn refusal(&self, ws: &str, down: bool) -> Option<&'static str> {
        if self.unreadable || down {
            return None;
        }
        let Some(apps) = &self.apps else {
            return Some(READING);
        };
        let offered = apps.rows.iter().any(|app| app.workspace == ws)
            || apps.problems.iter().any(|problem| problem.workspace == ws);

        (!offered).then_some(NOTHING)
    }

    pub(crate) const fn hover(&mut self, over: bool) {
        self.over_button = over;
    }

    pub(crate) fn close_from_outside(&mut self) {
        if !self.over_button {
            self.close();
        }
    }

    pub(crate) const fn is_shown(&self) -> bool {
        self.open_for.is_some()
    }

    pub(crate) fn is_open(&self, ws: &str) -> bool {
        self.open_for.as_deref() == Some(ws)
    }

    pub(crate) fn menu(&self, ws: &str) -> Menu {
        self.apps
            .as_ref()
            .map_or_else(Menu::default, |apps| menu(apps, ws))
    }

    pub(crate) fn uses(&self, ws: &str) -> Option<String> {
        self.procs.as_ref().and_then(|procs| uses(procs, ws))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    #[test]
    fn apps_is_offered_for_an_app_or_an_unreadable_view_only() {
        let read = |body: &str| {
            let mut menu = AppsMenu::default();
            menu.apply(&ViewKey::Apps, &Ok(body.to_owned()));
            menu
        };
        let none = r#"{"rows":[],"problems":[]}"#;
        let problem = r#"{"rows":[],"problems":[{"owner":"w1","workspace":"w1","repo":"api","reason":"bad"}]}"#;

        for (menu, ws, refusal) in [
            (AppsMenu::default(), "w1", Some(READING)),
            (read(none), "w1", Some(NOTHING)),
            (read(APPS), "w1", None),
            (read(APPS), "other", Some(NOTHING)),
            (read(problem), "w1", None),
            (read("not json"), "w1", None),
        ] {
            assert_eq!(menu.refusal(ws, false), refusal, "{ws}: {menu:?}");
        }
        assert_eq!(read(none).refusal("w1", true), None);
    }

    #[test]
    fn a_failed_read_says_so_over_the_last_good_one() {
        let mut menu = loaded();

        menu.apply(&ViewKey::Apps, &Ok("not json".to_owned()));

        assert_eq!(menu.note(&menu.menu("other")), Some(UNREADABLE));
    }

    #[test]
    fn a_read_that_drops_the_last_app_closes_the_open_menu() {
        let mut menu = loaded();
        menu.toggle("w1");

        menu.apply(
            &ViewKey::Apps,
            &Ok(r#"{"rows":[],"problems":[]}"#.to_owned()),
        );

        assert!(!menu.is_shown());
    }

    use super::*;

    const APPS: &str = include_str!("../../../proto/fixtures/gui/gui-apps.full.json");
    const PROCS: &str = r#"{"at":1,"groups":[{"name":"w1","kind":"workspace","urgent":false,"procs":3,"cpuPct":15.2,"rssKb":3250586,"roots":[],"subagents":[]}]}"#;

    fn loaded() -> AppsMenu {
        let mut menu = AppsMenu::default();
        menu.apply(&ViewKey::Apps, &Ok(APPS.to_owned()));
        menu
    }

    #[test]
    fn a_workspace_lists_its_own_apps_with_state_and_what_to_do() {
        let got = loaded().menu("w1");
        let shown: Vec<_> = got
            .rows
            .iter()
            .map(|row| (row.label.as_str(), row.port, row.state, row.toggle))
            .collect();

        assert_eq!(
            shown,
            [
                ("Site", Some(3000), "running", Toggle::Stop),
                ("Docs", Some(3001), "starting", Toggle::Stop),
                ("worker", None, "exited", Toggle::Start),
                ("Preview", None, "needs a feature branch", Toggle::Start),
            ]
        );
        assert_eq!(got.running(), 2);
        let openable: Vec<bool> = got.rows.iter().map(|row| row.url.is_some()).collect();
        assert_eq!(openable, [true, true, false, false]);
        assert_eq!(
            got.problems,
            ["api: /ws/w1/api/overbridge.yml: apps: expected a list"]
        );
    }

    #[test]
    fn a_press_names_the_app_of_the_workspace() {
        let call = loaded().menu("w1").rows[0].call();

        assert_eq!(call.action, Action::AppStop);
        assert_eq!(
            Value::Object(call.args.into_iter().collect()),
            serde_json::json!({"workspace": "w1", "id": "site", "repo": "web"})
        );
    }

    #[test]
    fn the_menu_says_reading_or_unreadable_before_it_says_nothing_to_run() {
        let mut menu = AppsMenu::default();
        let said = |menu: &AppsMenu| menu.note(&menu.menu("other"));

        assert_eq!(said(&menu), Some("Reading the apps…"));
        assert!(menu.apply(
            &ViewKey::Apps,
            &Err(FetchError::Unavailable("404".to_owned()))
        ));
        assert_eq!(said(&menu), Some("Cannot read apps"));
        assert!(menu.apply(&ViewKey::Apps, &Ok(APPS.to_owned())));
        assert_eq!(said(&menu), Some("No apps in this repo"));
    }

    #[test]
    fn escape_takes_only_the_menu_of_the_workspace_in_front() {
        let mut menu = loaded();
        menu.toggle("w1");

        assert!(!menu.close_for(Some("w2")));
        assert!(!menu.is_open("w1"));
        menu.toggle("w1");
        assert!(menu.close_for(Some("w1")));
    }

    #[test]
    fn a_workspace_with_no_apps_has_an_empty_menu() {
        assert_eq!(loaded().menu("other"), Menu::default());
    }

    #[test]
    fn usage_is_the_workspace_group_of_the_sample() {
        let mut menu = loaded();
        assert_eq!(menu.uses("w1"), None);

        assert!(!menu.apply(&ViewKey::Procs, &Ok(PROCS.to_owned())));

        assert_eq!(
            menu.uses("w1").as_deref(),
            Some("Using 15% CPU and 3.1 GB, in 3 processes")
        );
        assert_eq!(menu.uses("w2").as_deref(), Some("No processes"));
    }

    #[test]
    fn the_menu_is_open_for_one_workspace_only() {
        let mut menu = AppsMenu::default();

        assert!(menu.toggle("w1"));
        assert!(!menu.is_open("w2"));
        assert!(!menu.toggle("w1"));
        assert!(!menu.close());
    }
}
