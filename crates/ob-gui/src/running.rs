use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use jiff::tz::TimeZone;
use ob_gui_api::{Key, KeyOutcome, Modifiers, key_name};
use ob_gui_views::{FetchError, TableState};
use ob_proto::gui::{AppRow, AppStarter, AppUsage, Apps, AppsUsage, LeftOver, RunStatus};

use crate::apps_menu::{self, Row};
use crate::fleet;
use crate::pr_log::State;
use crate::requests_host::wall_time;
use crate::running_list::{self, Chip};
use crate::status_bar;

/// The workspace of the read-only main checkouts.
const CHECKOUTS: &str = "@explore";
pub(crate) const NO_APPS: &str = "No repo has apps to run";
pub(crate) const NONE_RUNNING: &str = "No app is running";
pub(crate) const NOTHING_MATCHES: &str = "Nothing matches";

/// Where a row's "Go to" leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Destination {
    Workspace(String),
    /// A main checkout's repo, on the Repos screen.
    Repo(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) app: Row,
    pub(crate) figures: Option<Figures>,
    pub(crate) owner: String,
    pub(crate) goes_to: Option<Destination>,
    pub(crate) problem: Option<&'static str>,
    pub(crate) left_over: bool,
    pub(crate) from_main: bool,
    /// Stopped with nothing left over: listed only by its chip.
    pub(crate) stopped: bool,
    pub(crate) started_by: Option<AppStarter>,
    pub(crate) started_at_ms: Option<u64>,
    preferred_port: Option<u16>,
}

pub(crate) const fn starter_name(starter: Option<AppStarter>) -> Option<&'static str> {
    match starter {
        Some(AppStarter::User) => Some("you"),
        Some(AppStarter::Agent) => Some("an agent"),
        Some(AppStarter::Unknown) | None => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Figures {
    pub(crate) cpu: String,
    pub(crate) memory: String,
    /// Empty where it is not read.
    pub(crate) gpu: String,
    pub(crate) up: String,
}

fn memory(kb: u64) -> String {
    const MIB: u64 = 1024;
    const GIB: u64 = 1024 * MIB;
    match kb {
        0..MIB => format!("{kb} KB"),
        _ if kb.saturating_add(MIB / 2) / MIB < 1024 => {
            format!("{} MB", kb.saturating_add(MIB / 2) / MIB)
        }
        _ => {
            let tenths = kb.saturating_mul(10).saturating_add(GIB / 2) / GIB;
            format!("{}.{} GB", tenths / 10, tenths % 10)
        }
    }
}

fn figures(used: &AppUsage) -> Figures {
    Figures {
        cpu: used
            .cpu_pct
            .map_or_else(String::new, |cpu| format!("{:.0}%", cpu.get())),
        memory: memory(used.memory_kb),
        gpu: used
            .gpu_pct
            .map_or_else(String::new, |gpu| format!("{:.0}%", gpu.get())),
        up: match used.up_seconds {
            0..60 => "<1m".to_owned(),
            seconds => fleet::age(seconds),
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Intent {
    Open(String),
    Toggle(Box<Row>),
    Restart(Box<Row>),
    Select(Box<Row>),
    Log(PathBuf),
    GoTo(Destination),
    Filter(Chip),
    Sort(usize),
    AskStop,
    Confirm,
    Cancel,
}

const fn problem(app: &AppRow) -> Option<&'static str> {
    match (app.left_over, app.status) {
        (Some(LeftOver::Gone), _) => Some("left over: workspace gone"),
        (Some(LeftOver::Finished), _) => Some("left over: workspace finished"),
        (Some(LeftOver::Unknown), _) => Some("left over"),
        (None, RunStatus::Exited) => Some("exited"),
        (None, _) => None,
    }
}

fn owned((workspace, repo, id): (&str, &str, &str)) -> (String, String, String) {
    (workspace.to_owned(), repo.to_owned(), id.to_owned())
}

impl Entry {
    pub(crate) fn title(&self) -> String {
        self.app.port.map_or_else(
            || self.app.label.clone(),
            |port| format!("{} on :{port}", self.app.label),
        )
    }

    pub(crate) fn started_at(&self, now_ms: u64, zone: &TimeZone) -> String {
        self.started_at_ms
            .map_or_else(String::new, |at| wall_time(at, now_ms, zone))
    }

    fn started(&self, now_ms: u64) -> Option<String> {
        let by = starter_name(self.started_by)?;
        let ago = self.started_at_ms.map(|at| {
            let secs = now_ms.saturating_sub(at) / 1000;

            match fleet::age(secs).as_str() {
                "now" => ", just now".to_owned(),
                age => format!(", {age} ago"),
            }
        });

        Some(format!("by {by}{}", ago.unwrap_or_default()))
    }

    fn port_reason(&self) -> Option<String> {
        let (port, preferred) = self.app.port.zip(self.preferred_port)?;

        Some(if port == preferred {
            format!(":{port} (preferred)")
        } else {
            format!(":{port} (:{preferred} taken)")
        })
    }

    pub(crate) fn facts(&self, now_ms: u64) -> Vec<(&'static str, String)> {
        let address = self.app.url.as_deref().map(printable);
        let status = self.figures.as_ref().map_or_else(
            || self.app.state.to_owned(),
            |used| {
                let cpu = match used.cpu.as_str() {
                    "" => String::new(),
                    cpu => format!("{cpu} CPU, "),
                };

                let gpu = match used.gpu.as_str() {
                    "" => String::new(),
                    gpu => format!("{gpu} GPU, "),
                };

                format!(
                    "{}, {cpu}{gpu}{}, up {}",
                    self.app.state, used.memory, used.up
                )
            },
        );
        let mut facts = vec![
            (
                "Address",
                address.unwrap_or_else(|| "not serving".to_owned()),
            ),
            ("Runs in", printable(&self.app.dir)),
            ("Status", status),
        ];
        facts.extend(self.started(now_ms).map(|started| ("Started", started)));
        facts.extend(self.port_reason().map(|reason| ("Port", reason)));

        facts
    }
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
        figures: None,
        owner: printable(&if main {
            format!("{} · {}", app.owner, app.repo)
        } else {
            app.owner.clone()
        }),
        goes_to: if main {
            Some(Destination::Repo(app.repo.clone()))
        } else {
            (app.left_over != Some(LeftOver::Gone))
                .then(|| Destination::Workspace(app.workspace.clone()))
        },
        problem: problem(app),
        left_over: app.left_over.is_some(),
        from_main: main,
        stopped: app.status == RunStatus::Stopped && app.left_over.is_none(),
        started_by: app.started_by,
        started_at_ms: app.started_at_ms,
        preferred_port: app.preferred_port,
    }
}

#[derive(Debug, Default)]
pub(crate) struct Running {
    apps: Option<Apps>,
    usage: HashMap<(String, String, String), AppUsage>,
    unreadable: bool,
    selected: Option<(String, String, String)>,
    /// The selected app after a read took it out of the list, shown until the cursor leaves it.
    held: Option<(String, String, String)>,
    failure: Option<String>,
    log: Option<(PathBuf, State)>,
    confirming: Vec<(String, String, String)>,
    chip: Option<Chip>,
    sort: TableState,
}

impl Running {
    /// The apps running now, counted by repo.
    pub(crate) fn running_by_repo(&self) -> BTreeMap<String, usize> {
        self.apps
            .iter()
            .flat_map(|apps| &apps.rows)
            .filter(|app| app.status == RunStatus::Running)
            .fold(BTreeMap::new(), |mut counts, app| {
                let count: &mut usize = counts.entry(app.repo.clone()).or_default();
                *count = count.saturating_add(1);
                counts
            })
    }

    /// The apps of a repo's read-only checkout, running first.
    pub(crate) fn of_checkout(&self, repo: &str) -> Vec<Entry> {
        let mut entries = self.all();
        entries.retain(|entry| {
            let (workspace, in_repo, _) = entry.app.key();
            workspace == CHECKOUTS && in_repo == repo
        });

        entries
    }

    /// Why a checkout's config could not be read, by repo.
    pub(crate) fn problems_of_checkout(&self) -> Vec<(String, String)> {
        self.apps
            .iter()
            .flat_map(|apps| &apps.problems)
            .filter(|problem| problem.workspace == CHECKOUTS)
            .map(|problem| (problem.repo.clone(), printable(&problem.reason)))
            .collect()
    }

    pub(crate) fn apply(&mut self, body: &Result<String, FetchError>) -> bool {
        let read = body
            .as_ref()
            .ok()
            .and_then(|text| serde_json::from_str::<Apps>(text).ok());
        let Some(apps) = read else {
            return !std::mem::replace(&mut self.unreadable, true);
        };
        let changed = self.unreadable || self.apps.as_ref() != Some(&apps);
        if self.selected.is_none() {
            self.pin();
        }
        let listed = self.cursor().is_some();
        self.apps = Some(apps);
        self.unreadable = false;
        if listed && self.cursor().is_none() {
            self.held = self.selected.clone();
        }
        if self.asking().is_empty() {
            self.confirming.clear();
        }

        changed
    }

    pub(crate) fn apply_usage(&mut self, body: &Result<String, FetchError>) -> bool {
        let read = body
            .as_ref()
            .ok()
            .and_then(|text| serde_json::from_str::<AppsUsage>(text).ok());
        let usage = read.map_or_else(HashMap::new, |read| {
            read.rows
                .into_iter()
                .map(|row| {
                    let key = (row.workspace.clone(), row.repo.clone(), row.id.clone());

                    (key, row)
                })
                .collect()
        });
        let before = (self.entries(), self.total_memory());
        if self.selected.is_none() {
            self.pin();
        }
        self.usage = usage;

        before != (self.entries(), self.total_memory())
    }

    fn used(&self, app: &Row) -> Option<&AppUsage> {
        let (workspace, repo, id) = app.key();

        self.usage
            .get(&(workspace.to_owned(), repo.to_owned(), id.to_owned()))
            .filter(|_| app.on)
    }

    pub(crate) fn total_memory(&self) -> Option<String> {
        let used: Vec<u64> = self
            .all()
            .iter()
            .filter_map(|entry| Some(self.used(&entry.app)?.memory_kb))
            .collect();

        (!used.is_empty()).then(|| memory(used.iter().sum()))
    }

    pub(crate) fn entries(&self) -> Vec<Entry> {
        let mut entries = self.all();
        entries.retain(|entry| {
            let (workspace, repo, id) = entry.app.key();
            let held = self.held.as_ref().is_some_and(|held| {
                (held.0.as_str(), held.1.as_str(), held.2.as_str()) == (workspace, repo, id)
            });

            held || self.chip.map_or(!entry.stopped, |chip| chip.matches(entry))
        });

        running_list::sorted(&self.sort, entries, |entry| self.used(&entry.app))
    }

    fn all(&self) -> Vec<Entry> {
        let Some(apps) = &self.apps else {
            return Vec::new();
        };
        let mut entries: Vec<Entry> = apps.rows.iter().map(|app| entry(app, &apps.rows)).collect();
        for entry in &mut entries {
            entry.figures = self.used(&entry.app).map(figures);
        }
        entries.sort_by_key(|entry| !entry.app.on);

        entries
    }

    pub(crate) fn left_over(&self) -> Vec<Entry> {
        let mut entries = self.all();
        entries.retain(|entry| entry.left_over);

        entries
    }

    pub(crate) fn asking(&self) -> Vec<Entry> {
        let mut entries = self.left_over();
        entries.retain(|entry| {
            let (workspace, repo, id) = entry.app.key();
            self.confirming.iter().any(|named| {
                (named.0.as_str(), named.1.as_str(), named.2.as_str()) == (workspace, repo, id)
            })
        });

        entries
    }

    pub(crate) fn chips(&self) -> [(Chip, usize, bool); 6] {
        let entries = self.all();

        Chip::ALL.map(|chip| {
            let count = entries.iter().filter(|entry| chip.matches(entry)).count();

            (chip, count, self.chip == Some(chip))
        })
    }

    /// Whether any app's GPU use is read, which draws the column.
    pub(crate) fn reads_gpu(&self) -> bool {
        self.all().iter().any(|entry| {
            self.used(&entry.app)
                .is_some_and(|used| used.gpu_pct.is_some())
        })
    }

    pub(crate) fn headings(&self) -> [(usize, String); 11] {
        running_list::headings(&self.sort)
    }

    pub(crate) fn filter(&mut self, chip: Chip) {
        self.pin();
        self.held = None;
        self.chip = (self.chip != Some(chip)).then_some(chip);
        if self.cursor().is_none() {
            self.selected = None;
            self.pin();
        }
    }

    pub(crate) fn sort_by(&mut self, column: usize) {
        self.pin();
        running_list::sort_by(&mut self.sort, column);
    }

    fn pin(&mut self) {
        if let Some(entry) = self.selected() {
            self.select(&entry.app);
        }
    }

    pub(crate) fn ask(&mut self) {
        self.confirming = self
            .left_over()
            .iter()
            .map(|entry| owned(entry.app.key()))
            .collect();
    }

    pub(crate) fn cancel(&mut self) {
        self.confirming.clear();
    }

    pub(crate) fn confirmed(&mut self) -> Vec<Row> {
        let rows = self.asking().into_iter().map(|entry| entry.app).collect();
        self.confirming.clear();
        self.failure = None;

        rows
    }

    pub(crate) fn count(&self) -> Option<usize> {
        self.apps.as_ref().map(status_bar::running_count)
    }

    pub(crate) fn note(&self) -> Option<&'static str> {
        match &self.apps {
            _ if self.unreadable => Some(apps_menu::UNREADABLE),
            None => Some(apps_menu::READING),
            Some(apps) if apps.rows.is_empty() => Some(NO_APPS),
            Some(_) => self.entries().is_empty().then_some(match self.chip {
                None => NONE_RUNNING,
                Some(_) => NOTHING_MATCHES,
            }),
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

    pub(crate) fn selected(&self) -> Option<Entry> {
        let mut entries = self.entries();
        let at = self.position(&entries)?;

        Some(entries.swap_remove(at))
    }

    pub(crate) fn log_wanted(&self) -> Option<PathBuf> {
        self.selected().map(|entry| entry.app.log)
    }

    pub(crate) fn tailed(&mut self, path: PathBuf, state: State) -> bool {
        if self.log_wanted().as_ref() != Some(&path) {
            return false;
        }
        let read = Some((path, state));
        let changed = self.log != read;
        self.log = read;

        changed
    }

    pub(crate) fn log_of(&self, path: &Path) -> Option<&State> {
        self.log
            .as_ref()
            .filter(|(read, _)| read == path)
            .map(|(_, state)| state)
    }

    pub(crate) fn failed(&mut self, verb: &str, row: &Row, said: &str) {
        let said = printable(&format!("{verb} {} failed: {}", row.label, said.trim_end()));
        self.failure = Some(match self.failure.take() {
            Some(earlier) => format!("{earlier}\n{said}"),
            None => said,
        });
    }

    pub(crate) fn opened(&mut self) {
        self.failure = None;
        self.confirming.clear();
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
        let key = owned(row.key());
        if self.held.as_ref() != Some(&key) {
            self.held = None;
        }
        self.selected = Some(key);
    }

    pub(crate) fn key(&mut self, key: &Key) -> (KeyOutcome, Option<Intent>) {
        let sorts = matches!(key_name(key).as_str(), "S" | "<" | ">")
            || (key.modifiers == Modifiers::SHIFT && matches!(key.name.as_str(), "," | "."));
        if key.modifiers != Modifiers::NONE && !sorts {
            return (KeyOutcome::Ignored, None);
        }
        if !self.confirming.is_empty() {
            let intent = match key.name.as_str() {
                "enter" => Some(Intent::Confirm),
                "escape" => {
                    self.cancel();
                    None
                }
                _ => None,
            };

            return (KeyOutcome::Consumed, intent);
        }
        if sorts {
            self.pin();
            let gpu = self.reads_gpu();
            running_list::sort_key(&mut self.sort, key, gpu);

            return (KeyOutcome::Consumed, None);
        }
        if let Some(chip) = Chip::ALL.into_iter().find(|chip| chip.key() == key.name) {
            self.filter(chip);

            return (KeyOutcome::Consumed, None);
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
            "r" => current.filter(|entry| entry.app.restartable).map(|entry| {
                self.select(&entry.app);
                Intent::Restart(Box::new(entry.app.clone()))
            }),
            "l" => current.map(|entry| Intent::Log(entry.app.log.clone())),
            "g" => current
                .and_then(|entry| entry.goes_to.clone())
                .map(Intent::GoTo),
            "x" => {
                self.ask();
                None
            }
            _ => return (KeyOutcome::Ignored, None),
        };

        (KeyOutcome::Consumed, intent)
    }
}

pub(crate) fn follows(first: bool, offset: f32, max_offset: f32) -> bool {
    first || offset <= 1.0 - max_offset
}

#[cfg(test)]
mod tests {
    use ob_action::Action;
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
    fn only_apps_that_are_not_stopped_are_listed_running_ones_first() {
        let shown: Vec<_> = loaded()
            .entries()
            .into_iter()
            .map(|entry| (entry.owner, entry.app.label, entry.app.state, entry.goes_to))
            .collect();
        let shown: Vec<_> = shown
            .iter()
            .map(|(owner, label, state, to)| {
                let to = to.as_ref().map(|to| match to {
                    Destination::Workspace(ws) => ("workspace", ws.as_str()),
                    Destination::Repo(repo) => ("repo", repo.as_str()),
                });

                (owner.as_str(), label.as_str(), *state, to)
            })
            .collect();

        assert_eq!(
            shown,
            [
                ("w1", "Site", "running", Some(("workspace", "w1"))),
                ("w1", "Docs", "starting", Some(("workspace", "w1"))),
                (
                    "review-7",
                    "Docs",
                    "running",
                    Some(("workspace", "review-7"))
                ),
                ("w1", "worker", "exited", Some(("workspace", "w1"))),
            ]
        );
        assert_eq!(loaded().count(), Some(2));
    }

    #[test]
    fn memory_takes_the_unit_its_rounded_figure_fits() {
        assert_eq!(
            [512, 153_600, 1_048_063, 1_048_064, 1_572_864].map(memory),
            ["512 KB", "150 MB", "1023 MB", "1.0 GB", "1.5 GB"]
        );
    }

    #[test]
    fn a_running_app_shows_its_figures_and_adds_to_the_total() {
        const USAGE: &str = include_str!("../../../proto/fixtures/gui/gui-apps-usage.full.json");
        let mut running = loaded();

        assert_eq!(running.total_memory(), None);
        assert!(running.apply_usage(&Ok(USAGE.to_owned())));
        assert!(!running.apply_usage(&Ok(USAGE.to_owned())));

        let shown: Vec<_> = running
            .entries()
            .into_iter()
            .filter_map(|entry| {
                let figures = entry.figures?;

                Some((entry.owner, figures.cpu, figures.memory, figures.up))
            })
            .collect();
        let shown: Vec<_> = shown
            .iter()
            .map(|(owner, cpu, memory, up)| {
                (owner.as_str(), cpu.as_str(), memory.as_str(), up.as_str())
            })
            .collect();

        assert_eq!(
            shown,
            [
                ("w1", "38%", "150 MB", "10m"),
                ("w1", "12%", "1.5 GB", "<1m"),
                ("review-7", "0%", "512 KB", "15m"),
            ]
        );
        assert_eq!(running.total_memory(), Some("1.6 GB".to_owned()));
        assert_eq!(
            running.selected().map(|entry| entry.facts(0)[2].clone()),
            Some(("Status", "running, 38% CPU, 150 MB, up 10m".to_owned()))
        );
        assert!(running.apply_usage(&Err(FetchError::Unavailable("502".to_owned()))));
        assert_eq!(running.total_memory(), None);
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
            Some(Intent::GoTo(Destination::Workspace("w1".to_owned())))
        );
        let Some(Intent::Toggle(row)) = press(&mut running, "s") else {
            panic!("s toggles");
        };
        assert_eq!(row.call().action, Action::AppStop);

        press(&mut running, "6");
        assert_eq!(under_cursor(&running).1, "Preview");
        assert_eq!(press(&mut running, "s"), None);
        assert_eq!(press(&mut running, "enter"), None);

        press(&mut running, "j");
        assert_eq!(
            press(&mut running, "g"),
            Some(Intent::GoTo(Destination::Repo("web".to_owned())))
        );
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
    fn stopping_the_left_over_apps_names_them_first_and_stops_only_those() {
        let mut running = loaded();
        let problems: Vec<_> = running
            .entries()
            .into_iter()
            .filter_map(|entry| entry.problem.map(|why| (entry.app.label, why)))
            .collect();
        assert_eq!(
            problems,
            [
                ("Site".to_owned(), "left over: workspace finished"),
                ("Docs".to_owned(), "left over: workspace finished"),
                ("worker".to_owned(), "exited"),
            ]
        );

        press(&mut running, "x");
        assert_eq!(press(&mut running, "s"), None);
        press(&mut running, "escape");
        assert_eq!(running.asking().len(), 0);

        press(&mut running, "x");
        let reused = APPS.replacen("\"leftOver\": \"finished\"", "\"leftOver\": null", 1);
        assert!(running.apply(&Ok(reused)));
        assert_eq!(press(&mut running, "enter"), Some(Intent::Confirm));

        let stopped: Vec<_> = running
            .confirmed()
            .into_iter()
            .map(|row| (row.call().action, row.label))
            .collect();
        assert_eq!(stopped, [(Action::AppStop, "Docs".to_owned())]);
        assert_eq!(running.asking().len(), 0);
    }

    #[test]
    fn a_failure_says_what_the_command_said_until_the_next_press() {
        let mut running = loaded();
        let row = running.entries().swap_remove(3).app;

        running.failed("Start", &row, "port 3000 is taken\n\u{1b}[31mby node\n");

        assert_eq!(
            running.failure(),
            Some("Start worker failed: port 3000 is taken\n[31mby node")
        );
        running.pressed(&row);
        assert_eq!(running.failure(), None);
        assert_eq!(under_cursor(&running).1, "worker");
    }

    #[test]
    fn restart_is_offered_only_for_a_running_app_and_the_log_for_any() {
        let mut running = loaded();

        let Some(Intent::Restart(row)) = press(&mut running, "r") else {
            panic!("r restarts");
        };
        assert_eq!(row.restart_call().action, Action::AppRestart);

        for _ in 0..3 {
            press(&mut running, "j");
        }
        assert_eq!(under_cursor(&running).1, "worker");
        assert_eq!(press(&mut running, "r"), None);
        let Some(Intent::Log(path)) = press(&mut running, "l") else {
            panic!("l opens the log");
        };
        assert_eq!(Some(path), running.log_wanted());
    }

    #[test]
    fn a_log_read_is_kept_only_for_the_selected_app_and_redraws_on_change() {
        let mut running = loaded();
        let first = running.log_wanted().expect("a selection");
        let read = || State::Read("ready".to_owned());

        assert_eq!(
            [
                running.tailed(first.clone(), read()),
                running.tailed(first.clone(), read()),
            ],
            [true, false]
        );
        assert_eq!(running.log_of(&first), Some(&read()));

        press(&mut running, "j");
        assert!(!running.tailed(first.clone(), State::Read("late".to_owned())));
        assert_eq!(running.log_of(&first), Some(&read()));
    }

    #[test]
    fn the_panel_says_where_the_app_serves_and_runs() {
        let entry = loaded().selected().expect("a selection");

        assert_eq!(entry.title(), "Site on :3000");
        assert_eq!(
            entry.facts(0)[0],
            ("Address", "http://localhost:3000/".to_owned())
        );
    }

    #[test]
    fn the_panel_says_who_started_it_and_why_it_has_its_port() {
        for (by, preferred, started, port) in [
            (
                AppStarter::User,
                3000,
                "by you, 5m ago",
                ":3000 (preferred)",
            ),
            (
                AppStarter::Agent,
                3001,
                "by an agent, 5m ago",
                ":3000 (:3001 taken)",
            ),
        ] {
            let mut entry = loaded().selected().expect("a selection");
            entry.started_by = Some(by);
            entry.started_at_ms = Some(1_000);
            entry.preferred_port = Some(preferred);

            assert_eq!(
                entry.facts(301_000)[3..],
                [("Started", started.to_owned()), ("Port", port.to_owned())]
            );
        }
    }

    #[test]
    fn it_says_reading_then_unreadable_and_keeps_the_last_rows() {
        let down = Err(FetchError::Unavailable("404".to_owned()));
        let mut running = Running::default();
        assert_eq!(running.note(), Some("Reading the apps…"));

        assert!(running.apply(&Ok(APPS.to_owned())));
        assert_eq!(running.note(), None);
        assert!(running.apply(&down));

        assert_eq!(running.note(), Some("Cannot read apps"));
        assert_eq!(running.entries().len(), 4);
    }

    fn shown(running: &Running) -> Vec<String> {
        running
            .entries()
            .into_iter()
            .map(|entry| format!("{} {}", entry.owner, entry.app.label))
            .collect()
    }

    #[test]
    fn a_chip_narrows_the_rows_and_counts_every_app() {
        let mut running = loaded();
        let cases: [(&str, &[&str]); 3] = [
            ("1", &["w1 Site", "w1 Docs", "w1 worker"]),
            ("6", &["w1 Preview", "main · web Site"]),
            ("6", &["w1 Site", "w1 Docs", "review-7 Docs", "w1 worker"]),
        ];

        for (key, want) in cases {
            press(&mut running, key);

            assert_eq!(shown(&running), want, "{key}");
            assert_eq!(
                running.chips().map(|(_, count, _)| count),
                [3, 4, 0, 1, 0, 2],
                "{key}"
            );
        }
    }

    #[test]
    fn a_chip_that_matches_nothing_says_so_and_offers_no_row() {
        let mut running = loaded();
        let unstarted = APPS.replace("\"startedBy\": \"user\"", "\"startedBy\": \"unknown\"");
        running.apply(&Ok(unstarted));

        press(&mut running, "4");

        assert_eq!(running.note(), Some("Nothing matches"));
        assert_eq!(press(&mut running, "s"), None);
        assert_eq!(running.left_over().len(), 2);
    }

    #[test]
    fn a_column_sorts_both_ways_and_the_cursor_stays_on_its_app() {
        let mut running = loaded();

        running.sort_by(0);

        assert_eq!(
            shown(&running),
            ["w1 Docs", "review-7 Docs", "w1 Site", "w1 worker"]
        );
        assert_eq!(running.cursor(), Some(2));
        assert_eq!(running.headings()[0].1, "App ↑");

        running.key(&Key {
            name: "s".to_owned(),
            modifiers: Modifiers::SHIFT,
        });

        assert_eq!(shown(&running)[0], "w1 worker");
        assert_eq!(running.headings()[0].1, "App ↓");
    }

    #[test]
    fn memory_sorts_the_largest_first_with_unmeasured_apps_last() {
        const USAGE: &str = include_str!("../../../proto/fixtures/gui/gui-apps-usage.full.json");
        let mut running = loaded();
        running.apply_usage(&Ok(USAGE.to_owned()));

        running.sort_by(6);

        assert_eq!(
            shown(&running)[..3],
            ["w1 Docs", "w1 Site", "review-7 Docs"]
        );
    }

    #[test]
    fn a_usage_sample_that_reorders_the_rows_leaves_the_cursor_on_its_app() {
        const USAGE: &str = include_str!("../../../proto/fixtures/gui/gui-apps-usage.full.json");
        let mut running = loaded();
        running.sort_by(6);
        running.selected = None;

        running.apply_usage(&Ok(USAGE.to_owned()));

        assert_eq!(shown(&running)[0], "w1 Docs");
        assert_eq!(under_cursor(&running).1, "Site");
    }

    #[test]
    fn a_list_with_every_app_stopped_says_none_is_running() {
        let mut running = Running::default();
        let stopped = APPS
            .replace("\"running\"", "\"stopped\"")
            .replace("\"starting\"", "\"stopped\"")
            .replace("\"exited\"", "\"stopped\"")
            .replace("\"finished\"", "null");
        running.apply(&Ok(stopped));

        assert_eq!(running.note(), Some("No app is running"));
        assert_eq!(running.chips().map(|(_, count, _)| count)[5], 6);
    }

    #[test]
    fn the_selected_app_stays_listed_after_it_stops_until_the_cursor_leaves_it() {
        let mut running = loaded();
        for _ in 0..3 {
            press(&mut running, "j");
        }

        running.apply(&Ok(APPS.replace("\"exited\"", "\"stopped\"")));
        assert_eq!(under_cursor(&running).1, "worker");
        press(&mut running, "k");

        assert_eq!(shown(&running), ["w1 Site", "w1 Docs", "review-7 Docs"]);
    }

    #[test]
    fn a_row_says_when_its_app_started() {
        let mut entry = loaded().selected().expect("a selection");
        entry.started_at_ms = Some(1_000);

        assert_eq!(entry.started_at(301_000, &TimeZone::UTC), "00:00");
        entry.started_at_ms = None;
        assert_eq!(entry.started_at(301_000, &TimeZone::UTC), "");
    }

    #[test]
    fn a_log_is_followed_only_from_its_end() {
        for (first, offset, followed) in [
            (true, 0.0, true),
            (false, -200.0, true),
            (false, -120.0, false),
        ] {
            assert_eq!(follows(first, offset, 200.0), followed, "{first} {offset}");
        }
    }
}
