//! The Repos screen: every registered repo on the left, then all of them in a table or the picked one's page.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Div, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use ob_gui_api::control_ids::{
    REPOS_ALL, REPOS_COMMIT, REPOS_FAILED_RUN, REPOS_FIX_MAIN, REPOS_OPEN_FIX, REPOS_SELECT,
    REPOS_STOP_FIX,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{CheckResult, Folds, HeaderJob, MainCi, MainState, Theme, Token, passed_words};
use ob_gui_views::{FetchError, main_job};
use ob_proto::gui::{MainCheckResult, Repo, RepoCheckout, RepoState, Repos};

use crate::ci_view::{self, OnFold, OnOpen, Tree};
use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::repos_page::{self, Intent};
use crate::running::Running;
use crate::{repos_release, sidebar, status_bar};

pub(crate) type OnIntent = Rc<dyn Fn(Intent, &mut Window, &mut App)>;

/// What a press on a repo's fix controls asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FixPress {
    Start(String),
    Stop(String),
    Open(String),
}

/// What a repo offers for its red main.
#[derive(Debug, PartialEq, Eq)]
enum Fix<'row> {
    Nothing,
    Offer,
    Starting,
    /// The workspace whose agent fixes it, red or not, for as long as it exists.
    Running(&'row str),
}

/// What the fix controls need from the screen.
#[derive(Clone, Copy)]
struct Fixing<'screen> {
    starting: &'screen BTreeSet<String>,
    on_intent: &'screen OnIntent,
}

fn fix_of<'row>(row: &'row Repo, starting: &BTreeSet<String>) -> Fix<'row> {
    if starting.contains(&row.repo) {
        return Fix::Starting;
    }

    match (&row.fix, row.state) {
        (Some(ws), _) => Fix::Running(ws),
        (None, RepoState::Failing) => Fix::Offer,
        (None, _) => Fix::Nothing,
    }
}

fn fix_button(
    id: String,
    label: &'static str,
    press: FixPress,
    theme: &Theme,
    on_intent: &OnIntent,
) -> Div {
    let selector = id.clone();
    let on_intent = Rc::clone(on_intent);

    let control = match press {
        FixPress::Start(_) => REPOS_FIX_MAIN,
        FixPress::Stop(_) => REPOS_STOP_FIX,
        FixPress::Open(_) => REPOS_OPEN_FIX,
    };

    div().flex_none().debug_selector(move || selector).child(
        Button::new(SharedString::from(id), label, theme).on_press(
            control,
            move |_, window, cx| {
                cx.stop_propagation();
                on_intent(Intent::Fix(press.clone()), window, cx);
            },
        ),
    )
}

fn fix_buttons(row: &Repo, theme: &Theme, fixing: Fixing<'_>) -> Vec<Div> {
    let repo = &row.repo;
    let on_intent = fixing.on_intent;

    match fix_of(row, fixing.starting) {
        Fix::Nothing => vec![],
        Fix::Starting => vec![ink(Token::InkMuted, "Starting an agent\u{2026}", theme)],
        Fix::Offer => vec![fix_button(
            format!("repos-fix-{repo}"),
            "Fix main",
            FixPress::Start(repo.clone()),
            theme,
            on_intent,
        )],
        Fix::Running(ws) => vec![
            fix_button(
                format!("repos-stop-{repo}"),
                "Stop",
                FixPress::Stop(ws.to_owned()),
                theme,
                on_intent,
            ),
            fix_button(
                format!("repos-open-{repo}"),
                "Open the workspace",
                FixPress::Open(ws.to_owned()),
                theme,
                on_intent,
            ),
        ],
    }
}

#[derive(Default)]
pub(crate) struct ReposScreen {
    /// The repo whose page is shown; none shows them all.
    pub(crate) picked: Option<String>,
    scroll: ScrollHandle,
    read: Option<Repos>,
    checkouts: BTreeMap<String, RepoCheckout>,
    /// The CI workflows opened or closed by hand.
    pub(crate) folds: Folds,
    /// The repos whose Fix main is not answered yet: a second press or a Stop would race the start.
    pub(crate) starting: BTreeSet<String>,
}

impl ReposScreen {
    pub(crate) fn pick(&mut self, repo: Option<String>) {
        self.picked = repo;
        self.reveal();
    }

    /// Returns whether to redraw. A failed read keeps the last one.
    pub(crate) fn apply(&mut self, body: &Result<String, FetchError>) -> Result<bool, String> {
        let text = body.as_ref().map_err(ToString::to_string)?;
        let found: Repos =
            serde_json::from_str(text).map_err(|error| format!("bad repo list: {error}"))?;
        let first = self.read.is_none();
        let changed = self.read.as_ref() != Some(&found);
        self.read = Some(found);
        if first {
            self.reveal();
        }

        Ok(changed)
    }

    /// Returns whether to redraw. A failed read keeps the last one.
    pub(crate) fn apply_checkout(
        &mut self,
        repo: &str,
        body: &Result<String, FetchError>,
    ) -> Result<bool, String> {
        let text = body.as_ref().map_err(ToString::to_string)?;
        let found: RepoCheckout =
            serde_json::from_str(text).map_err(|error| format!("bad checkout: {error}"))?;
        let changed = self.checkouts.get(repo) != Some(&found);
        self.checkouts.insert(repo.to_owned(), found);

        Ok(changed)
    }

    fn reveal(&self) {
        let repos = self.read.iter().flat_map(|read| &read.repos);
        let found = self.picked.as_ref().and_then(|picked| {
            repos
                .enumerate()
                .find_map(|(index, row)| (row.repo == *picked).then_some(index))
        });
        // "All repos" takes the first row
        if let Some(index) = found {
            self.scroll.scroll_to_item(index.saturating_add(1));
        }
    }
}

const fn state_words(state: RepoState) -> &'static str {
    match state {
        RepoState::Passing => "Passing",
        RepoState::Failing => "Failing",
        RepoState::Running => "Running",
        RepoState::NoCi => "No CI",
        RepoState::NoGithub => "No GitHub repository",
        RepoState::NotRead | RepoState::Unknown => "Not read",
    }
}

/// None for a repo with nothing read, which takes no status mark.
fn main_of(row: &Repo) -> Option<MainCi> {
    row.main.as_ref().and_then(sidebar::main_ci)
}

/// Such as `Broken since #12 by sam, 2 merges on top`.
fn broke_words(row: &Repo) -> Option<String> {
    let main = row.main.as_ref()?;
    let broke = main.broke.as_ref()?;
    let merge = broke
        .pr
        .map_or_else(|| "a direct push".to_owned(), |pr| format!("#{pr}"));
    let by = broke
        .author
        .as_ref()
        .map_or_default(|author| format!(" by {author}"));
    let on_top = match broke.on_top {
        0 => String::new(),
        1 => ", 1 merge on top".to_owned(),
        count => format!(", {count} merges on top"),
    };

    Some(format!("Broken since {merge}{by}{on_top}"))
}

/// The newest results, oldest first; nothing when the history was not read.
fn history(row: &Repo, theme: &Theme) -> Option<Div> {
    let past = &row.main.as_ref()?.history;
    let dot = |result: &MainCheckResult| match result {
        MainCheckResult::Passed => status_bar::main_mark(MainState::Passing, theme),
        MainCheckResult::Failed => status_bar::main_mark(MainState::Failing, theme),
        MainCheckResult::Running => status_bar::main_mark(MainState::Running, theme),
        MainCheckResult::Skipped | MainCheckResult::Unknown => {
            ink(Token::InkMuted, "\u{2013}", theme)
        }
    };

    (!past.is_empty()).then(|| {
        let selector = format!("repos-history-{}", row.repo);
        div()
            .debug_selector(move || selector)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S4)))
            .children(past.iter().rev().map(dot))
    })
}

/// The state, then the checks that are not passing, such as `Failing · 2 failed · 1 running`.
fn summary(row: &Repo) -> String {
    let main = main_of(row);
    let counted = |result, word| {
        let count = main
            .iter()
            .flat_map(|main| &main.checks)
            .filter(|check| check.result == result)
            .count();
        (count > 0).then(|| format!("{count} {word}"))
    };
    let unread = main.as_ref().map_or(0, |main| main.unread);

    [
        Some(state_words(row.state).to_owned()),
        counted(CheckResult::Failed, "failed"),
        counted(CheckResult::Running, "running"),
        (unread > 0).then(|| format!("{unread} unread")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

/// What a row and a page say about a repo's head commit.
#[derive(Debug, Default, PartialEq, Eq)]
struct Facts {
    commit: Option<String>,
    subject: Option<String>,
    read: Option<String>,
    commit_url: Option<String>,
    failed_run: Option<String>,
}

fn facts(row: &Repo, now: u64) -> Facts {
    let Some(read) = &row.main else {
        return Facts::default();
    };
    let branch = read.branch.as_deref().unwrap_or("main");
    let commit = read.head.as_deref().map_or_else(
        || branch.to_owned(),
        |head| format!("{branch} @ {}", head.chars().take(7).collect::<String>()),
    );
    let failed_run = main_of(row)
        .filter(|_| row.state == RepoState::Failing)
        .and_then(|main| status_bar::main_url(&main).map(str::to_owned));

    Facts {
        commit: Some(commit),
        subject: read.headline.clone(),
        read: read
            .at
            .map(|at| format!("read {}", status_bar::since(at, now))),
        commit_url: read.url.clone(),
        failed_run,
    }
}

pub(crate) fn ink(token: Token, value: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_color(paint(theme, Some(token)))
        .child(value.into())
}

fn mark(row: &Repo, theme: &Theme) -> Div {
    main_of(row).map_or_else(
        || ink(Token::InkMuted, "\u{2013}", theme),
        |main| status_bar::main_mark(main.state, theme),
    )
}

fn line(theme: &Theme, picked: bool) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S8)))
        .bg(paint(
            theme,
            Some(if picked { Token::Selected } else { Token::Deck }),
        ))
}

fn failed_button(repo: &str, url: String, theme: &Theme) -> Div {
    let id = format!("repos-failed-{repo}");
    let selector = id.clone();

    div().flex_none().debug_selector(move || selector).child(
        Button::new(SharedString::from(id), "Open the failed run", theme).on_press(
            REPOS_FAILED_RUN,
            move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&url);
            },
        ),
    )
}

fn all_row(picked: bool, theme: &Theme, on_intent: &OnIntent) -> impl IntoElement + use<> {
    let on_intent = Rc::clone(on_intent);

    line(theme, picked)
        .child(ink(Token::InkBright, "All repos", theme).typeset(text::LABEL_STRONG))
        .id("repos-all")
        .debug_selector(|| "repos-all".to_owned())
        .clickable_unless(picked, theme)
        .on_press(REPOS_ALL, move |_, window, cx| {
            on_intent(Intent::Pick(None), window, cx);
        })
}

fn list_row(
    row: &Repo,
    running: usize,
    picked: bool,
    theme: &Theme,
    on_intent: &OnIntent,
) -> impl IntoElement + use<> {
    let id = SharedString::from(format!("repos-{}", row.repo));
    let selector = id.clone();
    let repo = row.repo.clone();
    let on_intent = Rc::clone(on_intent);

    line(theme, picked)
        .child(mark(row, theme))
        .child(
            ink(Token::InkBright, row.repo.clone(), theme)
                .typeset(text::LABEL_STRONG)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .when(running > 0, |line| {
            line.child(ink(Token::InkMuted, format!("{running} running"), theme).flex_none())
        })
        .id(id)
        .debug_selector(move || selector.to_string())
        .clickable_unless(picked, theme)
        .on_press(REPOS_SELECT, move |_, window, cx| {
            on_intent(Intent::Pick(Some(repo.clone())), window, cx);
        })
}

fn table_row(row: &Repo, now: u64, theme: &Theme, fixing: Fixing<'_>) -> impl IntoElement + use<> {
    let id = SharedString::from(format!("repos-row-{}", row.repo));
    let selector = id.clone();
    let repo = row.repo.clone();
    let on_intent = Rc::clone(fixing.on_intent);
    let facts = facts(row, now);
    let cell = |token, value: String| ink(token, value, theme).flex_1().min_w_0().truncate();

    line(theme, false)
        .flex_wrap()
        .child(mark(row, theme))
        .child(cell(Token::InkBright, row.repo.clone()).typeset(text::LABEL_STRONG))
        .child(
            div()
                .flex_none()
                .w(px(f32::from(size::HISTORY)))
                .children(history(row, theme)),
        )
        .child(cell(Token::Ink, summary(row)))
        .child(cell(Token::InkMuted, facts.commit.unwrap_or_default()))
        .child(cell(Token::Ink, facts.subject.unwrap_or_default()).flex_grow_1())
        .child(cell(Token::InkMuted, facts.read.unwrap_or_default()))
        .children(
            facts
                .failed_run
                .map(|url| failed_button(&row.repo, url, theme)),
        )
        .children(
            broke_words(row).map(|words| ink(Token::InkMuted, words, theme).w_full().truncate()),
        )
        .children(
            row.release
                .as_ref()
                .map(|release| repos_release::line(release, now, theme)),
        )
        // a line of their own: beside the cells they squeeze the row's words
        .when(fix_of(row, fixing.starting) != Fix::Nothing, |line| {
            line.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(f32::from(space::S8)))
                    .children(
                        matches!(fix_of(row, fixing.starting), Fix::Running(_))
                            .then(|| ink(Token::Ink, "Agent fixing main", theme)),
                    )
                    .children(fix_buttons(row, theme, fixing)),
            )
        })
        .id(id)
        .debug_selector(move || selector.to_string())
        .clickable(theme)
        .on_press(REPOS_SELECT, move |_, window, cx| {
            on_intent(Intent::Pick(Some(repo.clone())), window, cx);
        })
}

/// The default branch's job graph, when its head ran any check.
fn ci_graph(
    row: &Repo,
    folds: &Folds,
    now: u64,
    theme: &Theme,
    on_intent: &OnIntent,
) -> Option<Div> {
    let main = main_of(row)?;
    if main.checks.is_empty() {
        return None;
    }
    let jobs: Vec<HeaderJob> = main.checks.iter().map(main_job).collect();
    let on_intent = Rc::clone(on_intent);
    let on_fold: OnFold = Rc::new(move |scope, workflow, open, window, cx| {
        let fold = Intent::Fold {
            scope,
            workflow,
            open,
        };
        on_intent(fold, window, cx);
    });
    let on_open: OnOpen = Rc::new(|url, _, cx| cx.open_url(&url));
    let drawn = Tree {
        scope: &row.repo,
        jobs: &jobs,
        cut: main.unread > 0,
        folds,
        on_fold: &on_fold,
        on_open: &on_open,
    };
    let selector = format!("repos-ci-{}", row.repo);
    let title = ci_view::with_left(passed_words(&jobs, main.unread > 0), &jobs, now);

    Some(
        div()
            .debug_selector(move || selector)
            .w_full()
            .flex()
            .flex_col()
            .gap(px(f32::from(space::S8)))
            .child(ink(Token::InkBright, format!("CI \u{b7} {title}"), theme))
            .child(ci_view::tree(&drawn, now, theme)),
    )
}

fn page(row: &Repo, running: usize, now: u64, theme: &Theme, fixing: Fixing<'_>) -> Div {
    let facts = facts(row, now);
    let selector = format!("repos-page-{}", row.repo);
    let commit = facts.commit.map(|commit| {
        let shown = ink(Token::Ink, commit, theme);
        match facts.commit_url {
            Some(url) => shown
                .underline()
                .id("repos-commit")
                .clickable(theme)
                .on_press(REPOS_COMMIT, move |_, _, cx| cx.open_url(&url))
                .into_any_element(),
            None => shown.into_any_element(),
        }
    });

    div()
        .debug_selector(move || selector)
        .flex()
        .flex_col()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .child(ink(Token::InkBright, row.repo.clone(), theme).typeset(text::READING))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(f32::from(space::S8)))
                .child(mark(row, theme))
                .child(ink(Token::Ink, summary(row), theme)),
        )
        .children(history(row, theme))
        .children(broke_words(row).map(|words| ink(Token::Ink, words, theme)))
        .children(commit)
        .children(
            facts
                .subject
                .map(|subject| ink(Token::InkBright, subject, theme)),
        )
        .children(facts.read.map(|read| ink(Token::InkMuted, read, theme)))
        .when(running > 0, |page| {
            page.child(ink(Token::Ink, format!("{running} running"), theme))
        })
        .children(
            facts
                .failed_run
                .map(|url| failed_button(&row.repo, url, theme)),
        )
        .children(
            matches!(fix_of(row, fixing.starting), Fix::Running(_))
                .then(|| ink(Token::Ink, "An agent is fixing main", theme)),
        )
        .child(
            div()
                .flex()
                .gap(px(f32::from(space::S8)))
                .children(fix_buttons(row, theme, fixing)),
        )
        .children(repos_release::grouped(row, now, theme))
}

pub(crate) fn screen(
    shown: &ReposScreen,
    running: &Running,
    theme: &Theme,
    on_intent: &OnIntent,
) -> impl IntoElement + use<> {
    let now = status_bar::epoch_ms();
    let fixing = Fixing {
        starting: &shown.starting,
        on_intent,
    };
    let picked = shown.picked.as_deref();
    let by_repo = running.running_by_repo();
    let apps = picked.map_or_default(|repo| running.of_checkout(repo));
    let problems = running.problems_of_checkout();
    let repos = shown.read.as_ref().map(|read| read.repos.as_slice());
    let count = |repo: &str| by_repo.get(repo).copied().unwrap_or_default();
    let note = match repos {
        None => Some("Reading repos\u{2026}"),
        Some([]) => Some("No repo is registered"),
        Some(_) => None,
    };
    let said =
        |value: &'static str| ink(Token::InkMuted, value, theme).p(px(f32::from(space::S12)));
    let list = repos.unwrap_or_default().iter().map(|row| {
        let here = picked == Some(row.repo.as_str());
        list_row(row, count(&row.repo), here, theme, on_intent)
    });
    let body = match (picked, repos) {
        (_, None) => vec![],
        (None, Some(repos)) => repos
            .iter()
            .map(|row| table_row(row, now, theme, fixing).into_any_element())
            .chain(
                repos_release::waiting(repos, now, theme)
                    .into_iter()
                    .map(IntoElement::into_any_element),
            )
            .collect(),
        (Some(picked), Some(repos)) => vec![
            repos
                .iter()
                .find(|row| row.repo == picked)
                .map_or_else(
                    || said("This repo is not registered"),
                    |row| {
                        let checkout = shown.checkouts.get(picked);
                        let main = repos_page::Main {
                            repo: picked,
                            checkout,
                            apps: &apps,
                            problems: &problems,
                        };
                        page(row, count(picked), now, theme, fixing)
                            .children(ci_graph(row, &shown.folds, now, theme, on_intent))
                            .child(repos_page::section(&main, now, theme, on_intent))
                            .p(px(f32::from(space::S12)))
                    },
                )
                .into_any_element(),
        ],
    };

    div()
        .size_full()
        .flex()
        .bg(paint(theme, Some(Token::Deck)))
        .child(
            div()
                .id("repos")
                .flex_none()
                .w(px(f32::from(size::SIDEBAR)))
                .h_full()
                .overflow_y_scroll()
                .track_scroll(&shown.scroll)
                .border_r_1()
                .border_color(paint(theme, Some(Token::Line)))
                .child(all_row(picked.is_none(), theme, on_intent))
                .children(list),
        )
        .child(
            // a new pick starts at the top
            div()
                .id(SharedString::from(format!(
                    "repos-shown-{}",
                    picked.unwrap_or_default()
                )))
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .children(note.map(said))
                .children(body),
        )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const REPOS: &str = include_str!("../../../proto/fixtures/gui/gui-repos.full.json");
    const NOW: u64 = 1_700_000_180_000;

    fn repos() -> Vec<Repo> {
        serde_json::from_str::<Repos>(REPOS).expect("fixture").repos
    }

    #[test]
    fn a_broken_main_names_the_merge_it_broke_on() {
        let api = repos().remove(0);
        let said = |pr, author: Option<&str>, on_top| {
            let mut row = api.clone();
            if let Some(main) = &mut row.main {
                main.broke = Some(ob_proto::gui::BreakingMerge {
                    pr,
                    author: author.map(str::to_owned),
                    on_top,
                });
            }
            broke_words(&row).unwrap_or_default()
        };

        assert_eq!(
            [
                said(Some(41), Some("sam"), 0),
                said(Some(41), None, 1),
                said(None, None, 3),
            ],
            [
                "Broken since #41 by sam",
                "Broken since #41, 1 merge on top",
                "Broken since a direct push, 3 merges on top",
            ]
        );
    }

    #[test]
    fn only_a_read_repo_takes_a_status_mark_and_the_rest_say_why() {
        let shown: Vec<(String, String, bool)> = repos()
            .iter()
            .map(|row| (row.repo.clone(), summary(row), main_of(row).is_some()))
            .collect();
        let expected = [
            ("api", "Failing \u{b7} 1 failed", true),
            ("docs", "No CI", false),
            ("site", "No GitHub repository", false),
            ("tool", "Running", true),
            ("web", "Passing", true),
        ];

        assert_eq!(
            shown,
            expected.map(|(repo, said, marked)| (repo.to_owned(), said.to_owned(), marked))
        );
    }

    #[test]
    fn a_red_main_offers_a_fix_and_a_fix_workspace_replaces_it() {
        let mut rows = repos();
        let idle = BTreeSet::new();
        let shown = |rows: &[Repo]| {
            rows.iter()
                .map(|row| (row.repo.clone(), format!("{:?}", fix_of(row, &idle))))
                .collect::<Vec<_>>()
        };
        let fixing = shown(&rows);
        for row in &mut rows {
            row.fix = None;
        }
        let offered = shown(&rows);
        let pending = BTreeSet::from(["api".to_owned()]);
        let starting = rows
            .first()
            .map(|row| fix_of(row, &pending) == Fix::Starting);
        assert_eq!(starting, Some(true));

        assert_eq!(
            (fixing.first(), offered.first(), offered.get(1)),
            (
                Some(&("api".to_owned(), "Running(\"fix-main-api\")".to_owned())),
                Some(&("api".to_owned(), "Offer".to_owned())),
                Some(&("docs".to_owned(), "Nothing".to_owned())),
            )
        );
    }

    #[test]
    fn only_a_failing_repo_links_its_failed_run() {
        let rows = repos();

        assert_eq!(
            facts(&rows[0], NOW),
            Facts {
                commit: Some("main @ 4bc95f7".to_owned()),
                subject: Some("feat: add the export route".to_owned()),
                read: Some("read 3m ago".to_owned()),
                commit_url: Some("https://github.com/acme/api/commit/4bc95f7".to_owned()),
                failed_run: Some("https://github.com/acme/api/actions/runs/1/job/2".to_owned()),
            }
        );
        assert_eq!(facts(&rows[4], NOW).failed_run, None);
        assert_eq!(facts(&rows[1], NOW), Facts::default());
    }
}
