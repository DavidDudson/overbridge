use std::rc::Rc;

use gpui::{
    AnyElement, App, Deferred, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, deferred, div, px,
};
use ob_gui_api::control_ids::{
    APPS_MENU, HEADER_BROWSER, HEADER_PLAN_WAITING, HEADER_PROPOSALS, HEADER_REQUESTS,
    PR_CHECKS_PIN, PR_COPY_LINK, PR_DETAILS, PR_FAILED_LOG, PR_LOG_CLOSE, PR_LOG_COPY, PR_MERGE,
    PR_OPEN, PR_REVIEWER, PR_ROW_DRAFT, PR_ROW_MERGE, TURNS_TOGGLE,
};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{CiMark, Header, HeaderPr, Theme, Token};

use crate::apps_menu::{Menu, Row};
use crate::apps_menu_view::{self, Panel};
use crate::ci_view;
use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::indicators::{Body, Indicator, Kind};
use crate::indicators_view::{self, Act, OnAct};
use crate::lines_view;
use crate::local_checks::{Strip, Table};
use crate::local_checks_view;
use crate::lucide::Lucide;
use crate::overlays::surface;
use crate::overlays::tooltip::Tooltip;
use crate::pr_header::{self, CARD_ROW, ROW};
use crate::pr_log::{PrLog, State};
use crate::pr_merge::RowActions;
use crate::sides::Content;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Press {
    Toggle,
    Close,
    Requests,
    Proposals,
    Plan,
    OverDetails(bool),
    OverChecks(bool),
    /// A click on the CI mark, which pins its popover.
    PinChecks,
    OverChecksPanel(bool),
    CloseChecks,
    /// The popover's way to the CI content.
    CiPanel,
    Merge,
    /// The URL of the PR to merge.
    RowMerge(String),
    /// The URL of the PR to mark ready or convert to draft.
    RowDraft(String),
    FailedLog,
    CloseLog,
    Open(String),
    Copy(String),
    Apps,
    CloseApps,
    OverApps(bool),
    /// Show or hide the workspace's browser.
    Browser,
    /// Show or hide the workspace's turns.
    Turns,
    AppLog(Row),
    App(Row),
    LocalChecks(local_checks_view::Act),
    Indicator(Act),
}

pub(crate) type OnPress = Rc<dyn Fn(Press, &mut Window, &mut App)>;

fn words(text: impl Into<String>, token: Token, theme: &Theme) -> impl IntoElement {
    div()
        .flex_none()
        .text_color(paint(theme, Some(token)))
        .child(text.into())
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct MergeButton {
    pub(crate) label: &'static str,
    pub(crate) disabled: bool,
}

/// The popover of failed jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failures {
    /// Epoch ms, for the time the CI still takes.
    Shown(u64),
    Hidden,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Bar<'a> {
    pub(crate) open: bool,
    pub(crate) failures: Failures,
    /// Said when neither the item nor a PR has a title.
    pub(crate) fallback: Option<&'a str>,
    pub(crate) merge: Option<MergeButton>,
    /// One per PR, in the header's order.
    pub(crate) rows: &'a [Option<RowActions>],
    pub(crate) failed_log: bool,
    pub(crate) log: Option<&'a PrLog>,
    pub(crate) apps: AppsBar<'a>,
    pub(crate) indicators: [Indicator; 4],
    /// The running and queued checks, and their popover's table while it is open.
    pub(crate) checks: Option<(&'a Strip, Option<&'a Table>)>,
    /// Whether the browser is on screen; none where it is not offered.
    pub(crate) browser: Option<bool>,
    /// Whether the turns are on screen.
    pub(crate) turns: bool,
    /// How many requests of the workspace wait; none hides the button.
    pub(crate) requests: usize,
    pub(crate) proposals: usize,
    /// Whether a plan of the workspace waits for approval; without one the button is hidden.
    pub(crate) plan_waiting: bool,
    /// The open indicator popover.
    pub(crate) peek: Option<(Kind, &'a Body)>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct AppsBar<'a> {
    pub(crate) offered: bool,
    pub(crate) menu: &'a Menu,
    pub(crate) uses: Option<&'a str>,
    pub(crate) open: bool,
    pub(crate) down: bool,
    pub(crate) note: Option<&'a str>,
}

fn title_row(
    header: &Header,
    bar: Bar<'_>,
    readers: [Option<AnyElement>; 2],
    theme: &Theme,
    on_press: &OnPress,
) -> impl IntoElement {
    let Bar {
        open,
        merge,
        failed_log,
        ..
    } = bar;
    let log = failed_log.then(|| {
        let on_press = Rc::clone(on_press);
        Button::new("pr-failed-log", "Failed log", theme)
            .in_bar()
            .on_press(PR_FAILED_LOG, move |_, window, cx| {
                on_press(Press::FailedLog, window, cx);
            })
    });
    let merge = merge.map(|merge| {
        let on_press = Rc::clone(on_press);
        Button::new("pr-merge", merge.label, theme)
            .in_bar()
            .disabled(merge.disabled)
            .on_press(PR_MERGE, move |_, window, cx| {
                on_press(Press::Merge, window, cx);
            })
    });
    let lead = pr_header::lead(header);
    let details = lead.map(|_| {
        let on_press = Rc::clone(on_press);
        IconButton::new("pr-details", Lucide::GitPullRequest, "PR details", theme)
            .on(open)
            .on_press(PR_DETAILS, move |_, window, cx| {
                on_press(Press::Toggle, window, cx);
            })
    });
    let details = details.map(|button| {
        let on_press = Rc::clone(on_press);
        div()
            .id("pr-details-hover")
            .flex_none()
            .on_hover(move |over, window, cx| on_press(Press::OverDetails(*over), window, cx))
            .child(button)
    });

    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .h(px(f32::from(ROW)))
        .pl(px(f32::from(space::S8)))
        .pr(px(f32::from(space::S8)))
        .children(
            header
                .item
                .clone()
                .map(|item| words(item, Token::InkMuted, theme)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(f32::from(size::HEADER_TITLE_MIN)))
                .truncate()
                .typeset(text::LABEL_STRONG)
                .child(
                    pr_header::title(header)
                        .or(bar.fallback)
                        .unwrap_or_default()
                        .to_owned(),
                ),
        )
        .children(
            header
                .priority
                .as_ref()
                .map(|priority| words(priority.name.clone(), Token::InkMuted, theme)),
        )
        .children(lead.and_then(|pr| checks_mark(pr, theme, on_press)))
        .children(log)
        .children(
            bar.checks
                .map(|(strip, _)| local_checks_view::strip(strip, ROW, theme, &on_check(on_press))),
        )
        .children(waiting_buttons(&bar, theme, on_press))
        .child(marks(bar.indicators, theme, on_press))
        .child(turns_button(bar.turns, theme, on_press))
        .children(readers.into_iter().flatten())
        .children(bar.browser.map(|on| browser_button(on, theme, on_press)))
        .children(
            bar.apps
                .offered
                .then(|| apps_button(bar.apps, theme, on_press)),
        )
        .children(merge)
        .children(details)
}

/// The header's CI mark: hovering it opens what failed; with no jobs a tooltip says the words.
fn checks_mark(pr: &HeaderPr, theme: &Theme, on_press: &OnPress) -> Option<AnyElement> {
    let checks = pr.checks.as_ref()?;
    let mark = ci_view::mark(CiMark::of_checks(checks), theme);

    if checks.jobs.is_empty() {
        let (words, _) = pr_header::checks_text(pr)?;

        return Some(Tooltip::new("pr-checks-tip", words, mark, theme).into_any_element());
    }
    let over = Rc::clone(on_press);
    let pin = Rc::clone(on_press);

    Some(
        div()
            .id("pr-checks-hover")
            .clickable(theme)
            .on_press(PR_CHECKS_PIN, move |_, window, cx| {
                pin(Press::PinChecks, window, cx);
            })
            .flex()
            .flex_none()
            .h_full()
            .items_center()
            .on_hover(move |entered, window, cx| {
                over(Press::OverChecks(*entered), window, cx);
            })
            .child(mark)
            .into_any_element(),
    )
}

#[derive(Debug, Clone, Copy)]
enum Waiting {
    Requests,
    Proposals,
    Plan,
}

fn waiting_buttons(
    bar: &Bar<'_>,
    theme: &Theme,
    on_press: &OnPress,
) -> impl Iterator<Item = impl IntoElement + use<>> {
    [
        (Waiting::Requests, bar.requests),
        (Waiting::Proposals, bar.proposals),
        (Waiting::Plan, usize::from(bar.plan_waiting)),
    ]
    .into_iter()
    .filter_map(move |(kind, count)| waiting_button(kind, count, theme, on_press))
}

fn waiting_button(
    kind: Waiting,
    count: usize,
    theme: &Theme,
    on_press: &OnPress,
) -> Option<impl IntoElement + use<>> {
    let (id, icon, control, press) = match kind {
        Waiting::Requests => (
            "header-requests",
            Content::Requests.icon(),
            HEADER_REQUESTS,
            Press::Requests,
        ),
        Waiting::Proposals => (
            "header-proposals",
            Content::Proposals.icon(),
            HEADER_PROPOSALS,
            Press::Proposals,
        ),
        Waiting::Plan => (
            "header-plan-waiting",
            Content::Plan.icon(),
            HEADER_PLAN_WAITING,
            Press::Plan,
        ),
    };
    let label = match kind {
        Waiting::Plan => "Plan to approve".to_owned(),
        Waiting::Requests | Waiting::Proposals => count.to_string(),
    };
    let on_press = Rc::clone(on_press);

    (count > 0).then(|| {
        let button = Button::new(id, label, theme).in_bar().icon(icon).on_press(
            control,
            move |_, window, cx| {
                on_press(press.clone(), window, cx);
            },
        );
        div()
            .flex_none()
            .debug_selector(move || id.to_owned())
            .child(button)
    })
}

fn turns_button(on: bool, theme: &Theme, on_press: &OnPress) -> impl IntoElement {
    let press = Rc::clone(on_press);
    let button = IconButton::new("header-turns", Lucide::History, "Turns", theme)
        .on(on)
        .on_press(TURNS_TOGGLE, move |_, window, cx| {
            press(Press::Turns, window, cx);
        });

    div()
        .flex_none()
        .debug_selector(|| "header-turns".to_owned())
        .child(button)
}

fn browser_button(on: bool, theme: &Theme, on_press: &OnPress) -> impl IntoElement {
    let press = Rc::clone(on_press);

    IconButton::new("header-browser", Lucide::Globe, "Browser", theme)
        .on(on)
        .on_press(HEADER_BROWSER, move |_, window, cx| {
            press(Press::Browser, window, cx);
        })
}

fn apps_button(apps: AppsBar<'_>, theme: &Theme, on_press: &OnPress) -> impl IntoElement {
    let running = apps.menu.running();
    let label = if running > 0 {
        running.to_string()
    } else {
        "Apps".to_owned()
    };
    let press = Rc::clone(on_press);
    let hover = Rc::clone(on_press);

    div()
        .id("apps-hover")
        .flex_none()
        .on_hover(move |over, window, cx| hover(Press::OverApps(*over), window, cx))
        .child(
            Button::new("apps", label, theme)
                .in_bar()
                .icon(Lucide::Play)
                .on_press(APPS_MENU, move |_, window, cx| {
                    press(Press::Apps, window, cx);
                }),
        )
}

fn pr_row(
    index: usize,
    (repo, pr): (&str, &HeaderPr),
    actions: Option<RowActions>,
    theme: &Theme,
    on_press: &OnPress,
) -> impl IntoElement {
    let (word, token) = pr_header::state_word(pr);
    let layer = pr
        .layer
        .map_or_default(|layer| format!(" {}/{}", layer.number, layer.of));
    let links = (!pr.url.is_empty()).then(|| {
        let open = Rc::clone(on_press);
        let copy = Rc::clone(on_press);
        let (opened, copied) = (pr.url.clone(), pr.url.clone());
        div()
            .flex()
            .gap(px(f32::from(space::S8)))
            .child(
                Button::new(("pr-open", index), "Open in browser", theme).on_press(
                    PR_OPEN,
                    move |_, window, cx| {
                        open(Press::Open(opened.clone()), window, cx);
                    },
                ),
            )
            .child(
                Button::new(("pr-copy", index), "Copy link", theme)
                    .icon(Lucide::Copy)
                    .on_press(PR_COPY_LINK, move |_, window, cx| {
                        copy(Press::Copy(copied.clone()), window, cx);
                    }),
            )
    });

    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .child(
            div()
                .flex()
                .gap(px(f32::from(space::S8)))
                .child(words(
                    format!("{repo} #{}{layer}", pr.number),
                    Token::InkMuted,
                    theme,
                ))
                .child(div().flex_1().min_w_0().truncate().child(pr.title.clone()))
                .child(words(word, token, theme)),
        )
        .children(reviewers(index, pr, theme, on_press))
        .children(
            pr.checks
                .as_ref()
                .zip(pr_header::checks_text(pr))
                .map(|(checks, (words, _))| {
                    let mark = ci_view::mark(CiMark::of_checks(checks), theme);

                    Tooltip::new(("pr-row-checks", index), words, mark, theme)
                }),
        )
        .children(links)
        .children(actions.map(|actions| row_actions(index, pr, actions, theme, on_press)))
}

/// Each reviewer with a page is a button to it.
fn reviewers(index: usize, pr: &HeaderPr, theme: &Theme, on_press: &OnPress) -> Option<Div> {
    (!pr.reviewers.is_empty()).then(|| {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .children(pr.reviewers.iter().enumerate().map(|(at, reviewer)| {
                let label = pr_header::reviewer_text(reviewer);
                if reviewer.url.is_empty() {
                    return words(label, Token::InkMuted, theme).into_any_element();
                }
                let open = Rc::clone(on_press);
                let url = reviewer.url.clone();

                div()
                    .id(("pr-reviewers", index))
                    .child(Button::new(("pr-reviewer", at), label, theme).on_press(
                        PR_REVIEWER,
                        move |_, window, cx| {
                            open(Press::Open(url.clone()), window, cx);
                        },
                    ))
                    .into_any_element()
            }))
    })
}

fn row_actions(
    index: usize,
    pr: &HeaderPr,
    actions: RowActions,
    theme: &Theme,
    on_press: &OnPress,
) -> Div {
    let (draft, merge) = (Rc::clone(on_press), Rc::clone(on_press));
    let (drafted, merged) = (pr.url.clone(), pr.url.clone());

    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .child(
            Button::new(("pr-row-draft", index), actions.draft_label, theme)
                .disabled(actions.draft_refusal.is_some())
                .on_press(PR_ROW_DRAFT, move |_, window, cx| {
                    draft(Press::RowDraft(drafted.clone()), window, cx);
                }),
        )
        .child(
            Button::new(("pr-row-merge", index), actions.merge_label, theme)
                .disabled(actions.merge_off)
                .on_press(PR_ROW_MERGE, move |_, window, cx| {
                    merge(Press::RowMerge(merged.clone()), window, cx);
                }),
        )
        .children(
            actions
                .draft_refusal
                .filter(|why| actions.merge_refusal != Some(*why))
                .into_iter()
                .chain(actions.merge_refusal)
                .map(|why| words(why.to_owned(), Token::InkMuted, theme)),
        )
}

fn details(
    header: &Header,
    actions: &[Option<RowActions>],
    theme: &Theme,
    on_press: &OnPress,
) -> impl IntoElement {
    let close = Rc::clone(on_press);
    let rows: Vec<_> = header
        .repos
        .iter()
        .flat_map(|repo| repo.prs.iter().map(|pr| (repo.repo.as_str(), pr)))
        .enumerate()
        .map(|(index, (repo, pr))| {
            let offered = actions.get(index).copied().flatten();

            pr_row(index, (repo, pr), offered, theme, on_press)
        })
        .collect();

    surface(div(), theme, radius::POPUP)
        .occlude()
        .w(px(440.0))
        .flex()
        .flex_col()
        .on_mouse_down_out(move |_, window, cx| close(Press::Close, window, cx))
        .children(rows)
}

fn log_panel(log: &PrLog, theme: &Theme, on_press: &OnPress) -> impl IntoElement {
    let close = Rc::clone(on_press);
    let copy = match &log.state {
        State::Read(text) => {
            let on_press = Rc::clone(on_press);
            let text = text.clone();
            Some(
                Button::new("pr-log-copy", "Copy", theme)
                    .in_bar()
                    .icon(Lucide::Copy)
                    .on_press(PR_LOG_COPY, move |_, window, cx| {
                        on_press(Press::Copy(text.clone()), window, cx);
                    }),
            )
        }
        State::Loading | State::Failed(_) => None,
    };
    let (body, token) = match &log.state {
        State::Loading => ("Reading the log…", Token::InkMuted),
        State::Read(text) => (text.as_str(), Token::Ink),
        State::Failed(why) => {
            lines_view::fault(why);
            ("Log unavailable", Token::InkMuted)
        }
    };

    surface(div(), theme, radius::POPUP)
        .occlude()
        .w(px(720.0))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(f32::from(space::S8)))
                .p(px(f32::from(space::S8)))
                .child(
                    div()
                        .flex_1()
                        .typeset(text::LABEL_STRONG)
                        .child(log.source.title()),
                )
                .children(copy)
                .child(
                    Button::new("pr-log-close", "Close", theme)
                        .in_bar()
                        .on_press(PR_LOG_CLOSE, move |_, window, cx| {
                            close(Press::CloseLog, window, cx);
                        }),
                ),
        )
        .child(
            div()
                .id("pr-log-body")
                .max_h(px(420.0))
                .overflow_y_scroll()
                .track_scroll(&log.scroll)
                .p(px(f32::from(space::S8)))
                .typeset(text::CODE)
                .text_color(paint(theme, Some(token)))
                .children(body.lines().map(|line| div().child(line.to_owned()))),
        )
}

fn marks(all: [Indicator; 4], theme: &Theme, on_press: &OnPress) -> impl IntoElement {
    indicators_view::buttons(all, ROW, theme, &on_act(on_press))
}

fn on_act(on_press: &OnPress) -> OnAct {
    let press = Rc::clone(on_press);

    Rc::new(move |act, window, cx| press(Press::Indicator(act), window, cx))
}

fn on_check(on_press: &OnPress) -> local_checks_view::OnAct {
    let press = Rc::clone(on_press);

    Rc::new(move |act, window, cx| press(Press::LocalChecks(act), window, cx))
}

/// A panel hanging under the title row, at its right.
fn dropped(panel: impl IntoElement) -> Deferred {
    deferred(
        div()
            .absolute()
            .top(px(f32::from(ROW)))
            .right(px(f32::from(space::S8)))
            .child(panel),
    )
}

pub(crate) fn header(
    header: &Header,
    bar: Bar<'_>,
    readers: [Option<AnyElement>; 2],
    theme: &Theme,
    on_press: &OnPress,
) -> AnyElement {
    let card = pr_header::card_line(header).map(|line| {
        div()
            .h(px(f32::from(CARD_ROW)))
            .px(px(f32::from(space::S8)))
            .truncate()
            .text_color(paint(theme, Some(Token::InkMuted)))
            .child(line)
    });
    let panel = bar.log.map(|log| dropped(log_panel(log, theme, on_press)));
    let popover = (bar.open && pr_header::lead(header).is_some())
        .then(|| dropped(details(header, bar.rows, theme, on_press)));

    let graph = pr_header::lead(header)
        .and_then(|pr| pr.checks.as_ref())
        .zip(match bar.failures {
            Failures::Shown(now) => Some(now),
            Failures::Hidden => None,
        })
        .map(|(checks, now)| {
            let close = Rc::clone(on_press);
            let over = Rc::clone(on_press);
            let open = Rc::clone(on_press);
            let panel = Rc::clone(on_press);
            let on_open: ci_view::OnOpen =
                Rc::new(move |url, window, cx| open(Press::Open(url), window, cx));

            deferred(
                div()
                    .absolute()
                    .top(px(f32::from(ROW)))
                    .right(px(f32::from(space::S8)))
                    .child(
                        surface(div(), theme, radius::POPUP)
                            .id("pr-checks-panel")
                            .occlude()
                            .on_hover(move |entered, window, cx| {
                                over(Press::OverChecksPanel(*entered), window, cx);
                            })
                            .on_mouse_down_out(move |_, window, cx| {
                                close(Press::CloseChecks, window, cx);
                            })
                            .child(ci_view::failures(
                                &checks.jobs,
                                now,
                                theme,
                                &on_open,
                                move |window, cx| panel(Press::CiPanel, window, cx),
                            )),
                    ),
            )
        });

    let apps = bar.apps.open.then(|| {
        let panel = Panel {
            menu: bar.apps.menu,
            uses: bar.apps.uses,
            down: bar.apps.down,
            note: bar.apps.note,
        };
        dropped(apps_menu_view::panel(&panel, theme, on_press))
    });

    let local = bar.checks.and_then(|(_, table)| table).map(|table| {
        dropped(local_checks_view::popover(
            table,
            theme,
            &on_check(on_press),
        ))
    });

    let peek = bar.peek.map(|(kind, body)| {
        dropped(indicators_view::popover(
            kind,
            body,
            theme,
            &on_act(on_press),
        ))
    });

    div()
        .relative()
        .flex_none()
        .w_full()
        .flex()
        .flex_col()
        .border_b_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(title_row(header, bar, readers, theme, on_press))
        .children(card)
        .children(popover)
        .children(local)
        .children(panel)
        .children(apps)
        .children(peek)
        .children(graph)
        .into_any_element()
}
