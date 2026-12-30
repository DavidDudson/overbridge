//! What the browser side does, decided without a window.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_browser::{
    DEFAULT_IDLE_CLOSE_MINUTES, Drive, Emulation, MouseKind, Preset, ProfileScope, profile_dir,
};
use ob_gui_api::Size;
use ob_proto::gui::{AppBrowser, AppRow, CheckoutBrowser, RunStatus};
use serde::{Deserialize, Serialize};

/// The newest steps the dock lists.
const DOCK_STEPS: usize = 5;

/// Where one step of the agent stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepState {
    Done,
    Now,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DockStep {
    pub(crate) what: String,
    pub(crate) took: String,
    pub(crate) state: StepState,
}

/// Under the page: what the agent did, while it has the browser or was stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Dock {
    pub(crate) heading: String,
    pub(crate) stopped: bool,
    pub(crate) steps: Vec<DockStep>,
}

/// None while the browser is the user's and no agent was stopped.
pub(crate) fn dock(drive: &Drive) -> Option<Dock> {
    if !drive.driving && !drive.stopped {
        return None;
    }

    let newest = drive.steps.len().checked_sub(1);
    let steps = drive
        .steps
        .iter()
        .enumerate()
        .skip(drive.steps.len().saturating_sub(DOCK_STEPS))
        .map(|(at, step)| {
            let state = match (Some(at) == newest, drive.stopped) {
                (false, _) => StepState::Done,
                (true, false) => StepState::Now,
                (true, true) => StepState::Stopped,
            };
            let took = match state {
                StepState::Done => step
                    .took_ms
                    .map_or_else(String::new, ob_time::duration::brief_millis),
                StepState::Now => "now".to_owned(),
                StepState::Stopped => "stopped".to_owned(),
            };

            DockStep {
                what: step.what.chars().filter(|one| !one.is_control()).collect(),
                took,
                state,
            }
        })
        .collect();
    let heading = match (drive.stopped, drive.count) {
        (false, _) => "What the agent did".to_owned(),
        (true, 0) => "The browser is yours. Claude is stopped.".to_owned(),
        (true, count) => format!("The browser is yours. Claude stopped at step {count}."),
    };

    Some(Dock {
        heading,
        stopped: drive.stopped,
        steps,
    })
}

/// The custom size before one is typed.
const CUSTOM: Emulation = Emulation::new(1024, 768, false);

/// The page size picked in the menu, with the custom one kept while another is picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredPage", into = "StoredPage")]
pub(crate) struct PageSize {
    pub(crate) preset: Preset,
    pub(crate) custom: Emulation,
}

/// As the layout file holds it.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct StoredPage {
    preset: String,
    custom: String,
}

impl Default for PageSize {
    fn default() -> Self {
        Self {
            preset: Preset::Fill,
            custom: CUSTOM,
        }
    }
}

impl From<StoredPage> for PageSize {
    fn from(stored: StoredPage) -> Self {
        Self {
            preset: Preset::named(&stored.preset).unwrap_or(Preset::Fill),
            custom: Emulation::parse(&stored.custom).unwrap_or(CUSTOM),
        }
    }
}

impl From<PageSize> for StoredPage {
    fn from(size: PageSize) -> Self {
        Self {
            preset: size.preset.name().to_owned(),
            custom: custom_text(size.custom),
        }
    }
}

pub(crate) fn custom_text(size: Emulation) -> String {
    format!("{}x{}", size.width, size.height)
}

/// The viewport the page is given and the size it is painted at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) page: Emulation,
    pub(crate) painted: Size,
}

impl Layout {
    /// `Fill`, and `Half` with no screen, take the whole `area`.
    pub(crate) fn of(size: PageSize, screen: (u32, u32), area: Size) -> Self {
        let page = size
            .preset
            .emulation(screen, size.custom)
            .unwrap_or_else(|| Emulation::new(area.width, area.height, false));

        Self::fitted(page, area)
    }

    /// `page` as it is, shrunk into `area`.
    pub(crate) fn fitted(page: Emulation, area: Size) -> Self {
        let (width, height) = page.fit((area.width, area.height));

        Self {
            page,
            painted: Size { width, height },
        }
    }

    /// Such as `390 × 844 at 62%`.
    pub(crate) fn label(self) -> String {
        let Emulation { width, height, .. } = self.page;

        let shrunk = self
            .page
            .shrunk_to(self.painted.width)
            .map(|percent| format!(" at {percent}%"));

        format!("{width} × {height}{}", shrunk.unwrap_or_default())
    }
}

/// The checkout whose profile a workspace's page uses, and the running app it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) repo: String,
    pub(crate) url: Option<String>,
}

fn ready(row: &AppRow) -> Option<&str> {
    (row.status == RunStatus::Running)
        .then_some(row.url.as_deref())
        .flatten()
}

/// The first running app of `ws`, else its first claimed repo; none with neither.
pub(crate) fn target(rows: &[AppRow], ws: &str, claims: &[String]) -> Option<Target> {
    rows.iter()
        .filter(|row| row.workspace == ws)
        .find_map(|row| {
            Some(Target {
                repo: row.repo.clone(),
                url: Some(ready(row)?.to_owned()),
            })
        })
        .or_else(|| {
            claims.first().map(|repo| Target {
                repo: repo.clone(),
                url: None,
            })
        })
}

/// The `browser` settings of `repo` in `ws`, the defaults where the server names none.
pub(crate) fn settings(browsers: &[CheckoutBrowser], ws: &str, repo: &str) -> AppBrowser {
    browsers
        .iter()
        .find(|at| at.workspace == ws && at.repo == repo)
        .map_or(
            AppBrowser {
                auto: false,
                off: false,
                idle_close_minutes: DEFAULT_IDLE_CLOSE_MINUTES,
            },
            |at| at.browser,
        )
}

/// Which workspaces a ready app should open the side of (`browser.mode: auto`).
#[derive(Debug, Default)]
pub(crate) struct AutoOpen {
    /// The auto apps that ran at the last read; `None` before the first, so a start of the window opens nothing.
    running: Option<BTreeSet<(String, String, String)>>,
    pending: BTreeSet<String>,
    hidden: BTreeSet<String>,
}

impl AutoOpen {
    pub(crate) fn observe(&mut self, rows: &[AppRow], browsers: &[CheckoutBrowser]) {
        let running: BTreeSet<_> = rows
            .iter()
            .filter(|row| {
                settings(browsers, &row.workspace, &row.repo).auto && ready(row).is_some()
            })
            .map(|row| (row.workspace.clone(), row.repo.clone(), row.id.clone()))
            .collect();

        if let Some(before) = &self.running {
            self.pending
                .extend(running.difference(before).map(|(ws, ..)| ws.clone()));
        }

        self.running = Some(running);
    }

    /// Whether to open `ws`'s side now; asked once per app that became ready.
    pub(crate) fn take(&mut self, ws: &str) -> bool {
        self.pending.remove(ws) && !self.hidden.contains(ws)
    }

    /// The user's hide holds until the user shows the side again.
    pub(crate) fn hidden(&mut self, ws: &str) {
        self.hidden.insert(ws.to_owned());
    }

    pub(crate) fn shown(&mut self, ws: &str) {
        self.hidden.remove(ws);
    }
}

/// Whether a browser hidden for `hidden` is to close; 0 minutes keeps it.
pub(crate) fn expired(hidden: Duration, minutes: u32) -> bool {
    minutes > 0 && hidden >= Duration::from_secs(u64::from(minutes).saturating_mul(60))
}

/// Whether `/proc/<pid>/stat` names a process of the group `pgid`.
fn in_group(stat: &str, pgid: u32) -> bool {
    // The command name may hold spaces and parentheses, so fields count from its last `)`.
    stat.rsplit_once(')')
        .and_then(|(_, fields)| fields.split_ascii_whitespace().nth(2))
        .is_some_and(|group| group.parse() == Ok(pgid))
}

/// The proportional set size in kB from `smaps_rollup`: a page shared by the browser's processes counts once.
fn proportional_kb(rollup: &str) -> Option<u64> {
    rollup
        .lines()
        .find_map(|line| line.strip_prefix("Pss:"))?
        .split_ascii_whitespace()
        .next()?
        .parse()
        .ok()
}

/// The memory of a process group; none without `/proc`.
pub(crate) fn group_memory_kb(pgid: u32) -> Option<u64> {
    let processes = std::fs::read_dir("/proc").ok()?;

    Some(
        processes
            .filter_map(|entry| {
                let dir = entry.ok()?.path();
                let stat = std::fs::read_to_string(dir.join("stat")).ok()?;

                in_group(&stat, pgid)
                    .then(|| std::fs::read_to_string(dir.join("smaps_rollup")).ok())
                    .flatten()
                    .and_then(|rollup| proportional_kb(&rollup))
            })
            .fold(0, u64::saturating_add),
    )
}

/// The browser's memory, named apart from the window's.
pub(crate) fn memory_label(kb: u64) -> String {
    format!("browser {} MB", kb.saturating_add(512) / 1024)
}

/// A length of the window in whole page pixels, nothing below zero.
pub(crate) const fn whole(length: f32) -> u32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a float cast saturates, and the sign is cut first"
    )]
    let whole = length.max(0.0) as u32;

    whole
}

/// The window scrolls content down with a negative delta, the page with a positive one.
pub(crate) fn wheel(delta_x: f32, delta_y: f32) -> MouseKind {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a scroll step is far inside i32, and a float cast saturates"
    )]
    let page = |delta: f32| -delta.round() as i32;

    MouseKind::Wheel {
        delta_x: page(delta_x),
        delta_y: page(delta_y),
    }
}

/// Always the workspace's own profile, whatever `browser.profile` says.
pub(crate) fn profile(root: &Path, repo: &str, ws: &str) -> Result<PathBuf, String> {
    profile_dir(&root.join(".overbridge"), ProfileScope::Workspace, repo, ws)
        .map_err(|why| why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_browser::Step;
    use pretty_assertions::assert_eq;

    fn row(ws: &str, id: &str, status: RunStatus) -> AppRow {
        serde_json::from_value(serde_json::json!({
            "owner": ws, "workspace": ws, "repo": "web", "id": id, "label": id,
            "status": "stopped", "available": true, "dir": "", "log": "",
            "url": format!("http://localhost/{id}"),
        }))
        .map(|row| AppRow { status, ..row })
        .unwrap()
    }

    #[test]
    fn the_page_is_the_running_apps_else_blank_on_the_first_claim() {
        let rows = [
            row("w1", "docs", RunStatus::Starting),
            row("w1", "site", RunStatus::Running),
        ];
        let claims = ["api".to_owned()];

        assert_eq!(
            target(&rows, "w1", &claims),
            Some(Target {
                repo: "web".to_owned(),
                url: Some("http://localhost/site".to_owned())
            })
        );
        assert_eq!(
            target(&rows, "w2", &claims),
            Some(Target {
                repo: "api".to_owned(),
                url: None
            })
        );
        assert_eq!(target(&rows, "w2", &[]), None);
    }

    fn browsers(auto: bool) -> [CheckoutBrowser; 1] {
        [CheckoutBrowser {
            workspace: "w1".to_owned(),
            repo: "web".to_owned(),
            browser: AppBrowser {
                auto,
                off: !auto,
                idle_close_minutes: 3,
            },
        }]
    }

    #[test]
    fn a_checkout_keeps_its_settings_with_no_app_declared() {
        let browsers = browsers(false);

        assert_eq!(settings(&browsers, "w1", "web").off, true);
        assert_eq!(settings(&browsers, "w2", "web").off, false);
    }

    #[test]
    fn only_an_app_that_becomes_ready_opens_an_auto_side() {
        let mut auto = AutoOpen::default();
        let running = [row("w1", "site", RunStatus::Running)];
        let stopped = [row("w1", "site", RunStatus::Stopped)];

        auto.observe(&running, &browsers(true));
        assert_eq!(auto.take("w1"), false);

        auto.observe(&stopped, &browsers(true));
        auto.observe(&running, &browsers(true));
        assert_eq!(auto.take("w1"), true);
        assert_eq!(auto.take("w1"), false);
    }

    #[test]
    fn a_restarted_server_does_not_undo_a_hide() {
        let mut auto = AutoOpen::default();
        let running = [row("w1", "site", RunStatus::Running)];
        auto.observe(&[], &browsers(true));
        auto.hidden("w1");

        auto.observe(&running, &browsers(true));
        assert_eq!(auto.take("w1"), false);

        auto.shown("w1");
        auto.observe(&[], &browsers(true));
        auto.observe(&running, &browsers(true));
        assert_eq!(auto.take("w1"), true);
    }

    #[test]
    fn a_manual_repo_never_opens_by_itself() {
        let mut auto = AutoOpen::default();
        auto.observe(&[], &browsers(false));

        auto.observe(&[row("w1", "site", RunStatus::Running)], &browsers(false));

        assert_eq!(auto.take("w1"), false);
    }

    #[test]
    fn a_hidden_browser_closes_after_its_minutes_unless_they_are_zero() {
        let cases = [(599, 10, false), (600, 10, true), (60_000, 0, false)];

        for (seconds, minutes, closes) in cases {
            assert_eq!(expired(Duration::from_secs(seconds), minutes), closes);
        }
    }

    #[test]
    fn only_a_process_of_the_group_counts_toward_the_browser() {
        let stat = "42 (chrome (gpu) x) S 1 40 40 0";
        let rollup = "Rss:  4096 kB\nPss:\t  2048 kB\n";

        assert_eq!((in_group(stat, 40), in_group(stat, 41)), (true, false));
        assert_eq!(proportional_kb(rollup), Some(2048));
    }

    #[test]
    fn a_held_page_keeps_its_size_and_scales_into_a_smaller_room() {
        let page = Emulation::new(800, 600, false);
        let room = Size {
            width: 400,
            height: 500,
        };

        let layout = Layout::fitted(page, room);

        assert_eq!(
            (layout.page, layout.painted.width, layout.painted.height),
            (page, 400, 300)
        );
    }

    #[test]
    fn the_picked_page_is_laid_out_in_the_room_and_labelled_with_its_scale() {
        let area = Size {
            width: 720,
            height: 800,
        };
        let laid = |preset, screen| {
            let layout = Layout::of(
                PageSize {
                    preset,
                    ..PageSize::default()
                },
                screen,
                area,
            );

            (layout.label(), layout.painted.width, layout.painted.height)
        };

        assert_eq!(
            [
                laid(Preset::Fill, (2560, 1440)),
                laid(Preset::Mobile, (2560, 1440)),
                laid(Preset::Laptop, (2560, 1440)),
                laid(Preset::Half, (2560, 1440)),
                laid(Preset::Half, (0, 0)),
            ],
            [
                ("720 × 800".to_owned(), 720, 800),
                ("390 × 844 at 95%".to_owned(), 369, 800),
                ("1440 × 900 at 50%".to_owned(), 720, 450),
                ("1280 × 1440 at 56%".to_owned(), 711, 800),
                ("720 × 800".to_owned(), 720, 800),
            ]
        );
    }

    #[test]
    fn a_stored_size_that_is_not_one_is_the_default() {
        let read = |json: &str| serde_json::from_str::<PageSize>(json).expect("reads");

        assert_eq!(
            read(r#"{"preset":"watch","custom":"10001x5"}"#),
            PageSize::default()
        );
    }

    #[test]
    fn scrolling_down_turns_into_a_positive_page_delta() {
        assert_eq!(
            wheel(0.0, -40.0),
            MouseKind::Wheel {
                delta_x: 0,
                delta_y: 40
            }
        );
    }

    #[test]
    fn each_workspace_browses_with_its_own_profile() {
        let dir = |ws| profile(Path::new("/root"), "web", ws).unwrap();

        assert_eq!(
            [dir("w1"), dir("w2")],
            [
                "/root/.overbridge/browser/web/w1",
                "/root/.overbridge/browser/web/w2"
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    fn the_dock_says_who_has_the_browser_and_where_the_agent_is() {
        let step = |what: &str, took_ms| Step {
            what: what.to_owned(),
            took_ms,
        };
        let drive = |driving, stopped| Drive {
            driving,
            stopped,
            steps: vec![step("Click", Some(800)), step("Type", None)],
            count: 7,
        };
        let cases = [
            (
                drive(true, false),
                "What the agent did",
                [("800ms", StepState::Done), ("now", StepState::Now)],
            ),
            (
                drive(false, true),
                "The browser is yours. Claude stopped at step 7.",
                [("800ms", StepState::Done), ("stopped", StepState::Stopped)],
            ),
        ];

        for (drive, heading, rows) in cases {
            let shown = dock(&drive).unwrap();

            assert_eq!(shown.heading, heading);
            assert_eq!(
                shown
                    .steps
                    .iter()
                    .map(|row| (row.took.as_str(), row.state))
                    .collect::<Vec<_>>(),
                rows
            );
        }
        assert_eq!(dock(&Drive::default()), None);
    }
}
