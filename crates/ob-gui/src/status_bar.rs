use std::cell::Cell;
use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Bounds, Div, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, px,
};
use gpui_component::plot::shape::{Arc, ArcData};
use gpui_component::status_bar::StatusBar as Bar;
use gpui_component::{Icon, Sizable as _};
use jiff::tz::TimeZone;
use ob_gui_api::control_ids::{ControlId, STATUS_REPO_CI};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{CheckResult, LimitRisk, MainCheck, MainCi, MainState, ServerFacts, Theme, Token};
use ob_gui_views::CheckIcon;
use ob_proto::gui::{Apps, Components, RunStatus};
use ob_proto::identity::BuildId;
use ob_units::{Duration as Span, Millis};

use crate::check_icon;
use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::error_log::{self, Fault};
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::overlays::tooltip;
use crate::screens::Screen;
use crate::versions;

type OnOpen = Rc<dyn Fn(Screen, &mut Window, &mut App)>;
type OnRepo = Rc<dyn Fn(&str, &mut Window, &mut App)>;

fn opens_repo(item: Stateful<Div>, repo: String, open: OnRepo, theme: &Theme) -> Stateful<Div> {
    item.clickable(theme)
        .on_press(STATUS_REPO_CI, move |_, window, cx| open(&repo, window, cx))
}
type OnChangelog = Rc<dyn Fn(&mut Window, &mut App)>;

/// So no state is told by colour alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Dot,
    Square,
    Ring,
}

const fn mark(state: MainState) -> (Mark, Token) {
    match state {
        MainState::Passing => (Mark::Dot, Token::StatusDone),
        MainState::Failing => (Mark::Square, Token::StatusFailed),
        MainState::Running => (Mark::Ring, Token::StatusAttention),
    }
}

const fn spent_token(risk: Option<LimitRisk>) -> Token {
    match risk {
        Some(LimitRisk::Low) => Token::StatusDone,
        Some(LimitRisk::Medium) => Token::StatusAttention,
        Some(LimitRisk::High) => Token::StatusFailed,
        None => Token::Ink,
    }
}

/// The reset time is epoch ms.
pub(crate) struct Limit {
    pub(crate) name: SharedString,
    pub(crate) percent: u8,
    pub(crate) resets_at: u64,
    pub(crate) risk: Option<LimitRisk>,
    pub(crate) projected: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Server {
    #[default]
    Connecting,
    Connected,
    Disconnected,
}

pub(crate) struct StatusFacts {
    pub(crate) server: Server,
    /// Read on hover, so a frame needs no redraw.
    pub(crate) heard: Rc<Cell<Option<Instant>>>,
    /// None until the server answers `/view/components`.
    pub(crate) components: Option<Rc<Components>>,
    /// This window's build.
    pub(crate) build: BuildId,
    pub(crate) mains: Vec<MainCi>,
    /// None while nothing counts the running apps, which leaves them out.
    pub(crate) apps: Option<u32>,
    pub(crate) limits: Vec<Limit>,
    /// The newest first; empty leaves the icon out.
    pub(crate) errors: Vec<Fault>,
    /// Changelog entries not yet seen, which marks the version.
    pub(crate) unseen: bool,
}

pub(crate) fn running_apps(body: &str) -> Option<u32> {
    let apps: Apps = serde_json::from_str(body).ok()?;
    u32::try_from(running_count(&apps)).ok()
}

pub(crate) fn running_count(apps: &Apps) -> usize {
    apps.rows
        .iter()
        .filter(|app| app.status == RunStatus::Running)
        .count()
}

/// Windows not reset by `now` (epoch ms).
pub(crate) fn limits(facts: &ServerFacts, now: u64) -> Vec<Limit> {
    [("5h", facts.five_hour), ("7d", facts.weekly)]
        .into_iter()
        .filter_map(|(name, window)| {
            window
                .filter(|window| window.resets_at > now)
                .map(|window| Limit {
                    name: name.into(),
                    percent: u8::try_from(window.pct).unwrap_or(100),
                    resets_at: window.resets_at,
                    risk: window.risk,
                    projected: window.projected,
                })
        })
        .collect()
}

/// Two units, such as `2h10m`, cut to whole minutes from a minute up.
pub(crate) fn spelled(span: Duration) -> String {
    let secs = span.as_secs();
    let whole = if secs < 60 {
        secs
    } else {
        secs.saturating_sub(secs % 60)
    };

    Span::from(Millis::from(whole.saturating_mul(1000))).to_string()
}

const fn said(server: Server) -> &'static str {
    match server {
        Server::Connecting => "Connecting\u{2026}",
        Server::Connected => "Connected",
        Server::Disconnected => "Server disconnected",
    }
}

fn event_tip(age: Option<Duration>) -> String {
    match age {
        None => "No event from the server yet".to_owned(),
        Some(age) if age.as_secs() == 0 => "Last event just now".to_owned(),
        Some(age) => format!("Last event {} ago", spelled(age)),
    }
}

/// The most check lines a tooltip lists; the rest are counted.
const TIP_CHECKS: usize = 30;

/// The word says the result too, so it is not told by colour alone.
const fn result_look(result: CheckResult) -> (Token, &'static str) {
    match result {
        CheckResult::Failed => (Token::StatusFailed, "failed"),
        CheckResult::Running => (Token::StatusRunning, "running"),
        CheckResult::Passed => (Token::StatusDone, "passed"),
        CheckResult::Skipped => (Token::InkMuted, "skipped"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TipLine {
    Title(String),
    Note(String),
    Check {
        icon: CheckIcon,
        token: Token,
        text: String,
    },
}

pub(crate) fn since(at: u64, now: u64) -> String {
    match Duration::from_millis(now.saturating_sub(at)) {
        age if age.as_secs() == 0 => "just now".to_owned(),
        age => format!("{} ago", spelled(age)),
    }
}

fn check_line(check: &MainCheck, now: u64) -> TipLine {
    let (token, word) = result_look(check.result);
    let started = check.started_at.map(|at| since(at, now));
    let took = check
        .started_at
        .zip(check.completed_at)
        .map(|(start, end)| spelled(Duration::from_millis(end.saturating_sub(start))));
    let facts: Vec<String> = [Some(word.to_owned()), started, took]
        .into_iter()
        .flatten()
        .collect();

    TipLine::Check {
        icon: CheckIcon::of_job(&check.name, crate::providers::PROVIDERS.vocabulary()),
        token,
        text: format!("{}: {}", check.name, facts.join(" \u{b7} ")),
    }
}

/// Checks by workflow, the worst first; commit statuses and other loose checks go under `Other`.
fn check_lines(checks: &[MainCheck], unread: u64, now: u64) -> Vec<TipLine> {
    let mut shown: Vec<&MainCheck> = checks.iter().collect();
    shown.sort_by_key(|check| (check.result, check.name.as_str()));
    shown.truncate(TIP_CHECKS);

    let mut groups: BTreeMap<&str, Vec<&MainCheck>> = BTreeMap::new();
    for check in shown {
        let workflow = check.workflow.as_deref().unwrap_or("Other");
        groups.entry(workflow).or_default().push(check);
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(_, checks)| checks.first().map(|check| check.result));

    let cut = checks.len().saturating_sub(TIP_CHECKS);
    let hidden = unread.saturating_add(u64::try_from(cut).unwrap_or(u64::MAX));
    groups
        .into_iter()
        .flat_map(|(workflow, checks)| {
            std::iter::once(TipLine::Title(workflow.to_owned()))
                .chain(checks.into_iter().map(move |check| check_line(check, now)))
        })
        .chain((hidden > 0).then(|| TipLine::Note(format!("+ {hidden} more"))))
        .collect()
}

/// The run that needs a look: the first failed, else one running, else the newest, else the commit.
pub(crate) fn main_url(main: &MainCi) -> Option<&str> {
    let web = |url: &str| url.starts_with("https://") || url.starts_with("http://");
    let linked = || {
        main.checks
            .iter()
            .filter(move |check| check.url.as_deref().is_some_and(web))
    };
    let of = |result| linked().find(move |check| check.result == result);

    of(CheckResult::Failed)
        .or_else(|| of(CheckResult::Running))
        .or_else(|| linked().max_by_key(|check| check.started_at))
        .and_then(|check| check.url.as_deref())
        .or(main.url.as_deref())
}

fn main_tip(main: &MainCi, now: u64) -> Vec<TipLine> {
    let branch = main.branch.as_deref().unwrap_or("main");
    let head = main
        .head
        .as_deref()
        .map_or_default(|head| format!(" @ {}", head.chars().take(7).collect::<String>()));
    let read = main.at.map(|at| format!("Read {}", since(at, now)));
    let checks = if main.checks.is_empty() {
        vec![TipLine::Note("No checks listed".to_owned())]
    } else {
        check_lines(&main.checks, main.unread, now)
    };

    let title = TipLine::Title(format!("{} \u{b7} {branch}{head}", main.repo));

    std::iter::once(title)
        .chain(read.map(TipLine::Note))
        .chain(checks)
        .collect()
}

fn tip_body(lines: &[TipLine], theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S4)))
        .children(lines.iter().map(|line| {
            match line {
                TipLine::Title(text) => div().child(SharedString::from(text.clone())),
                TipLine::Note(text) => div()
                    .text_color(paint(theme, Some(Token::InkMuted)))
                    .child(SharedString::from(text.clone())),
                TipLine::Check { icon, token, text } => row(space::S6)
                    .child(check_icon::drawn(*icon, size::CHECK_ICON, *token, theme))
                    .child(SharedString::from(text.clone())),
            }
        }))
}

fn limit_tip(name: &str, percent: u8, resets_at: u64, projected: Option<u64>, now: u64) -> String {
    let left = Duration::from_millis(resets_at.saturating_sub(now));
    let reset = if left.as_secs() == 0 {
        "resets now".to_owned()
    } else {
        format!("resets in {}", spelled(left))
    };

    let tip = format!("{name} limit: {percent}% used, {reset}");

    match projected {
        Some(projected) => format!("{tip}, projected {projected}% by then"),
        None => tip,
    }
}

pub(crate) fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

#[derive(IntoElement)]
pub(crate) struct StatusBar {
    facts: StatusFacts,
    theme: Theme,
    on_open: Option<OnOpen>,
    on_repo: Option<OnRepo>,
    on_changelog: Option<(ControlId, OnChangelog)>,
}

impl StatusBar {
    pub(crate) fn new(facts: StatusFacts, theme: &Theme) -> Self {
        Self {
            facts,
            theme: theme.clone(),
            on_open: None,
            on_repo: None,
            on_changelog: None,
        }
    }

    /// Takes a click on a repo's main CI, in place of `on_open`.
    pub(crate) fn on_repo(
        mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_repo = Some(Rc::new(handler));
        self
    }

    /// Without it the version is only words.
    pub(crate) fn on_press(
        mut self,
        control: ControlId,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_changelog = Some((control, Rc::new(handler)));
        self
    }

    pub(crate) fn on_open(
        mut self,
        handler: impl Fn(Screen, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }
}

struct Draw {
    theme: Theme,
    on_open: Option<OnOpen>,
}

impl Draw {
    /// Only an item that opens a screen looks clickable.
    fn item(&self, id: impl Into<SharedString>, opens: Option<Screen>) -> Stateful<Div> {
        let id: SharedString = id.into();
        let selector = id.clone();
        row(space::S4)
            .id(id)
            .debug_selector(move || selector.to_string())
            .when_some(self.on_open.clone().zip(opens), |item, (open, screen)| {
                item.clickable(&self.theme)
                    .on_press(screen.control(), move |_, window, cx| {
                        open(screen, window, cx);
                    })
            })
    }

    fn version(
        &self,
        version: String,
        unseen: bool,
        open: Option<(ControlId, OnChangelog)>,
    ) -> Stateful<Div> {
        let unseen = unseen.then(|| {
            shaped(Mark::Dot, Token::Signal, &self.theme)
                .debug_selector(|| "status-unseen".to_owned())
        });

        self.item("status-version", None)
            .child(version)
            .children(unseen)
            .when_some(open, |item, (control, open)| {
                item.clickable(&self.theme)
                    .on_press(control, move |_, window, cx| open(window, cx))
            })
    }

    fn main_item(&self, main: MainCi, on_repo: Option<OnRepo>) -> Stateful<Div> {
        let id = SharedString::from(format!("status-main-{}", main.repo));
        let opens = on_repo.is_none().then_some(Screen::Repos);
        let item = self
            .item(id, opens)
            .when_some(on_repo, |item, open| {
                opens_repo(item, main.repo.clone(), open, &self.theme)
            })
            .child(self.mark(main.state))
            .child(SharedString::from(main.repo.clone()));
        self.tipped_lines(item, move || main_tip(&main, epoch_ms()))
    }

    /// The tooltip text is made when the pointer asks for it.
    fn tipped(&self, item: Stateful<Div>, text: impl Fn() -> String + 'static) -> Stateful<Div> {
        let theme = self.theme.clone();
        item.tooltip(move |window, cx| tooltip::hovered(text().into(), theme.clone(), window, cx))
    }

    fn tipped_lines(
        &self,
        item: Stateful<Div>,
        lines: impl Fn() -> Vec<TipLine> + 'static,
    ) -> Stateful<Div> {
        let theme = self.theme.clone();
        item.tooltip(move |window, cx| {
            let lines = lines();
            tooltip::hovered_element(
                move |theme| tip_body(&lines, theme),
                theme.clone(),
                window,
                cx,
            )
        })
    }

    fn colour(&self, token: Token) -> gpui::Hsla {
        paint(&self.theme, Some(token))
    }

    fn mark(&self, state: MainState) -> Div {
        main_mark(state, &self.theme)
    }

    fn shape(&self, shape: Mark, token: Token) -> Div {
        shaped(shape, token, &self.theme)
    }

    fn ring(&self, percent: u8, risk: Option<LimitRisk>) -> impl IntoElement + use<> {
        let spent = self.colour(spent_token(risk));
        let left = self.colour(Token::Line);
        let end = f32::from(percent.min(100)) / 100.0 * TAU;
        canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, (), window, _| {
                let radius = f32::from(size::USAGE_RING) / 2.0;
                let ring = Arc::new().inner_radius(radius / 2.0).outer_radius(radius);
                ring.paint(&ArcData::new(&(), 0, 1.0, 0.0, TAU), left, &bounds, window);
                if end > 0.0 {
                    ring.paint(&ArcData::new(&(), 1, 1.0, 0.0, end), spent, &bounds, window);
                }
            },
        )
        .flex_none()
        .size(px(f32::from(size::USAGE_RING)))
    }
}

fn shaped(shape: Mark, token: Token, theme: &Theme) -> Div {
    let colour = paint(theme, Some(token));
    let base = div().flex_none().size(px(f32::from(size::STATUS_MARK)));
    match shape {
        Mark::Dot => base.rounded_full().bg(colour),
        Mark::Square => base.bg(colour),
        Mark::Ring => base.rounded_full().border_2().border_color(colour),
    }
}

/// Main CI's state as a shape and a colour.
pub(crate) fn main_mark(state: MainState, theme: &Theme) -> Div {
    let (shape, token) = mark(state);
    shaped(shape, token, theme)
}

/// None when nothing runs, which leaves the item out.
fn apps_label(running: u32) -> Option<String> {
    match running {
        0 => None,
        1 => Some("1 app running".to_owned()),
        count => Some(format!("{count} apps running")),
    }
}

fn row(gap: u16) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(gap)))
}

impl RenderOnce for StatusBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let draw = Draw {
            theme: self.theme,
            on_open: self.on_open,
        };
        let facts = self.facts;
        // shown while the server is away too, since the entries are built in
        let version = versions::version(facts.components.as_deref())
            .filter(|_| facts.server == Server::Connected)
            .unwrap_or_else(|| facts.build.version.clone());
        let version = draw.version(version, facts.unseen, self.on_changelog);
        let server = draw.item("status-server", None);
        let server = match facts.server {
            Server::Connecting => server.child(draw.shape(Mark::Ring, Token::StatusAttention)),
            Server::Connected => server.child(draw.shape(Mark::Dot, Token::StatusDone)),
            Server::Disconnected => server.child(draw.shape(Mark::Square, Token::StatusFailed)),
        }
        .child(version);
        let said = said(facts.server);
        let heard = facts.heard;
        let shown = facts
            .components
            .filter(|_| facts.server == Server::Connected);
        let build = facts.build;
        let server = draw.tipped(server, move || {
            let event = event_tip(heard.get().map(|at| at.elapsed()));
            shown.as_deref().map_or_else(
                || format!("{said}\n{event}"),
                |found| {
                    let listed = versions::tip(found, &build, epoch_ms(), &TimeZone::system());
                    format!("{said}\n{listed}\n{event}")
                },
            )
        });
        let on_repo = self.on_repo;
        let mains = (!facts.mains.is_empty()).then(|| {
            row(space::S8).children(
                facts
                    .mains
                    .into_iter()
                    .map(|main| draw.main_item(main, on_repo.clone())),
            )
        });
        let apps = facts.apps.and_then(apps_label);
        let limits = facts.limits.into_iter().map(|limit| {
            let id = SharedString::from(format!("status-limit-{}", limit.name));
            let item = draw
                .item(id, None)
                .child(draw.ring(limit.percent, limit.risk))
                .child(limit.name.clone());
            draw.tipped(item, move || {
                limit_tip(
                    &limit.name,
                    limit.percent,
                    limit.resets_at,
                    limit.projected,
                    epoch_ms(),
                )
            })
        });
        let errors = facts.errors;
        let errors = (!errors.is_empty()).then(|| {
            let item = draw.item("status-errors", None).child(
                Icon::new(Lucide::CircleX)
                    .with_size(px(f32::from(size::ICON)))
                    .text_color(draw.colour(Token::StatusFailed)),
            );
            draw.tipped(item, move || error_log::tip(&errors, epoch_ms(), spelled))
        });
        Bar::new()
            .h(px(f32::from(size::STATUS_BAR)))
            .flex_none()
            .w_full()
            .py_0()
            .px(px(f32::from(space::S16)))
            .typeset(text::CAPTION)
            .text_color(draw.colour(Token::InkMuted))
            // The library's two ends would clip the limits as fast as a long repo list.
            .child(
                row(space::S16)
                    .flex_1()
                    .min_w_0()
                    .child(
                        row(space::S16)
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(server)
                            .children(mains)
                            .children(
                                apps.map(|apps| {
                                    draw.item("status-apps", Some(Screen::Running))
                                        .child(apps)
                                }),
                            ),
                    )
                    .child(row(space::S16).children(limits).children(errors)),
            )
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::LimitWindow;

    use super::*;

    #[test]
    fn tooltips_say_how_long_ago_and_how_long_until() {
        let cases = [
            (event_tip(None), "No event from the server yet"),
            (
                event_tip(Some(Duration::from_millis(400))),
                "Last event just now",
            ),
            (
                event_tip(Some(Duration::from_secs(12))),
                "Last event 12s ago",
            ),
            (
                event_tip(Some(Duration::from_secs(125))),
                "Last event 2m ago",
            ),
            (
                limit_tip("5h", 43, 7_830_000, Some(61), 0),
                "5h limit: 43% used, resets in 2h10m, projected 61% by then",
            ),
            (
                limit_tip("7d", 9, 1_000, None, 2_000),
                "7d limit: 9% used, resets now",
            ),
        ];
        for (got, expected) in cases {
            assert_eq!(got, expected);
        }
    }

    fn check(name: &str, workflow: Option<&str>, result: CheckResult) -> MainCheck {
        MainCheck {
            name: name.to_owned(),
            workflow: workflow.map(str::to_owned),
            result,
            started_at: Some(60_000),
            completed_at: (result != CheckResult::Running).then_some(310_000),
            url: Some(format!("https://ci/{name}")),
            needs: Vec::new(),
        }
    }

    fn main_of(checks: Vec<MainCheck>) -> MainCi {
        MainCi {
            repo: "app".to_owned(),
            state: MainState::Failing,
            branch: Some("main".to_owned()),
            head: Some("4bc95f7afdeadbeef".to_owned()),
            url: Some("https://commit".to_owned()),
            at: Some(600_000),
            checks,
            unread: 0,
        }
    }

    #[test]
    fn a_main_tooltip_groups_checks_by_workflow_with_the_worst_first() {
        let main = main_of(vec![
            check("lint", Some("ci"), CheckResult::Passed),
            check("ext", None, CheckResult::Running),
            check("test", Some("ci"), CheckResult::Failed),
        ]);

        let line = |name: &str, token, text: &str| TipLine::Check {
            icon: CheckIcon::of_job(name, crate::providers::PROVIDERS.vocabulary()),
            token,
            text: text.to_owned(),
        };
        assert_eq!(
            main_tip(&main, 780_000),
            [
                TipLine::Title("app \u{b7} main @ 4bc95f7".to_owned()),
                TipLine::Note("Read 3m ago".to_owned()),
                TipLine::Title("ci".to_owned()),
                line(
                    "test",
                    Token::StatusFailed,
                    "test: failed \u{b7} 12m ago \u{b7} 4m"
                ),
                line(
                    "lint",
                    Token::StatusDone,
                    "lint: passed \u{b7} 12m ago \u{b7} 4m"
                ),
                TipLine::Title("Other".to_owned()),
                line("ext", Token::StatusRunning, "ext: running \u{b7} 12m ago"),
            ]
        );
    }

    #[test]
    fn a_long_check_list_is_cut_and_counted() {
        let checks = (0..32)
            .map(|index| check(&format!("c{index:02}"), Some("ci"), CheckResult::Passed))
            .collect::<Vec<_>>();

        let lines = check_lines(&checks, 0, 0);

        assert_eq!(lines.len(), 32);
        assert_eq!(lines.last(), Some(&TipLine::Note("+ 2 more".to_owned())));
    }

    #[test]
    fn a_failure_in_a_later_workflow_is_never_cut() {
        let mut checks = (0..31)
            .map(|index| check(&format!("c{index:02}"), Some("a"), CheckResult::Passed))
            .collect::<Vec<_>>();
        checks.push(check("deploy", Some("z"), CheckResult::Failed));

        let lines = check_lines(&checks, 5, 0);

        assert_eq!(lines.first(), Some(&TipLine::Title("z".to_owned())));
        assert_eq!(lines.last(), Some(&TipLine::Note("+ 7 more".to_owned())));
    }

    #[test]
    fn a_link_that_is_not_a_web_page_is_skipped() {
        let mut odd = check("a", None, CheckResult::Failed);
        odd.url = Some("file:///etc/passwd".to_owned());

        assert_eq!(main_url(&main_of(vec![odd])), Some("https://commit"));
    }

    #[test]
    fn a_click_opens_the_run_that_needs_a_look() {
        use CheckResult::{Failed, Passed, Running};
        let cases = [
            (
                vec![("a", Passed), ("b", Running), ("c", Failed)],
                "https://ci/c",
            ),
            (vec![("a", Passed), ("b", Running)], "https://ci/b"),
            (vec![("a", Passed)], "https://ci/a"),
            (vec![], "https://commit"),
        ];
        for (checks, expected) in cases {
            let checks = checks
                .into_iter()
                .map(|(name, result)| check(name, None, result))
                .collect();
            assert_eq!(main_url(&main_of(checks)), Some(expected));
        }
    }

    #[test]
    fn only_open_windows_the_server_knows_get_a_meter() {
        let facts = ServerFacts {
            five_hour: Some(LimitWindow {
                pct: 9,
                resets_at: 5,
                risk: None,
                projected: None,
            }),
            weekly: Some(LimitWindow {
                pct: 43,
                resets_at: 7,
                risk: None,
                projected: None,
            }),
            ..ServerFacts::default()
        };
        let got: Vec<_> = limits(&facts, 5)
            .into_iter()
            .map(|limit| (limit.name.to_string(), limit.percent, limit.resets_at))
            .collect();

        assert_eq!(got, [("7d".to_owned(), 43, 7)]);
    }

    #[test]
    fn only_running_apps_are_counted() {
        let body = include_str!("../../../proto/fixtures/gui/gui-apps.full.json");

        assert_eq!(running_apps(body), Some(2));
        assert_eq!(running_apps("not json"), None);
    }

    #[test]
    fn a_ring_is_coloured_by_its_risk() {
        let cases = [
            (Some(LimitRisk::Low), Token::StatusDone),
            (Some(LimitRisk::Medium), Token::StatusAttention),
            (Some(LimitRisk::High), Token::StatusFailed),
            (None, Token::Ink),
        ];
        for (risk, expected) in cases {
            assert_eq!(spent_token(risk), expected, "{risk:?}");
        }
    }

    #[test]
    fn apps_item_is_left_out_when_nothing_runs() {
        let cases = [
            (0, None),
            (1, Some("1 app running")),
            (3, Some("3 apps running")),
        ];
        for (running, expected) in cases {
            assert_eq!(apps_label(running).as_deref(), expected, "{running}");
        }
    }

    #[test]
    fn each_main_state_has_its_own_shape_and_colour() {
        let cases = [
            (MainState::Passing, (Mark::Dot, Token::StatusDone)),
            (MainState::Failing, (Mark::Square, Token::StatusFailed)),
            (MainState::Running, (Mark::Ring, Token::StatusAttention)),
        ];
        for (state, expected) in cases {
            assert_eq!(mark(state), expected, "{state:?}");
        }
    }
}
