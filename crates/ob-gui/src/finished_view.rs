//! The Finished screen: the removed workspaces on the left, the picked one's steps on the right. `FinishedPane` decides what
//! is shown; this only draws it.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, Div, Entity, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, div, img, px, relative,
};
use gpui_component::input::InputState;
use gpui_component::text::TextView;
use gpui_component::{Icon, Sizable as _};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ob_gui_api::control_ids::{
    FINISHED_DIFF_OPEN, FINISHED_FOLD, FINISHED_FOLD_ALL, FINISHED_LINK, FINISHED_RESTART,
    FINISHED_SELECT, FINISHED_TURN, FINISHED_TURN_READ,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{StepResult, Theme, Token};
use ob_gui_views::{
    FinishedPane, FinishedSection, LinkTarget, OpenTurn, TurnAct, TurnLog, TurnLogRow,
    child_of_row, ci_line, cost_rows, day_group, decided_by, found_elsewhere, left_line,
    left_lines, link_target, local_checks, outcome_by, outcome_word, row_age, row_facts,
    shipped_size, shipped_text, step_state, total_rows,
};
use ob_proto::gui::{
    FinishedCheck, FinishedFacts, FinishedLeft, FinishedLink, FinishedRow, FinishedStep,
    FinishedSummary,
};

use crate::check_icon::check_icon;
use crate::click_log::Press as _;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::controls::text_field::TextField;
use crate::finished_files::{Listed, file_count};
use crate::finished_release::{self, OnRepo};
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::match_text::marked;
use crate::overlays::tooltip::Tooltip;
use crate::requests_host::wall_time;
use crate::worker::open_link;
use crate::workspace_card::priority_named;
use crate::{lines_view, status_bar, step_list};

pub(crate) type OnSelect = Rc<dyn Fn(&str, &mut Window, &mut App)>;
/// Opens or closes one section, or all of them with none named.
pub(crate) type OnFold = Rc<dyn Fn(Option<FinishedSection>, &mut Window, &mut App)>;

/// Asks to start the named workspace, which ended at the given time, again.
pub(crate) type OnRestart = Rc<dyn Fn(&str, u64, &mut Window, &mut App)>;

pub(crate) type OnTurn = Rc<dyn Fn(TurnAct, &mut Window, &mut App)>;

pub(crate) type OnWhole = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the screen's presses do.
pub(crate) struct Handlers {
    pub(crate) select: OnSelect,
    pub(crate) fold: OnFold,
    pub(crate) restart: OnRestart,
    /// Opens the named repo's page.
    pub(crate) repo: OnRepo,
    pub(crate) turn: OnTurn,
    /// Opens the whole diff.
    pub(crate) whole: OnWhole,
}

/// The rows a layer of the Diff section lists before it only counts the rest.
const FILES_SHOWN: usize = 200;

fn ink(token: Token, value: impl Into<String>, theme: &Theme) -> Div {
    div()
        .text_color(paint(theme, Some(token)))
        .child(value.into())
}

fn said(value: &str, theme: &Theme) -> Div {
    ink(Token::InkMuted, value, theme).p(px(f32::from(space::S8)))
}

fn when(at: u64) -> String {
    wall_time(at, status_bar::epoch_ms(), &TimeZone::system())
}

fn group_of(at: u64, zone: &TimeZone) -> &'static str {
    day_group(at, status_bar::epoch_ms(), |ms| {
        i64::try_from(ms)
            .ok()
            .and_then(|ms| Timestamp::from_millisecond(ms).ok())
            .map_or(0, |at| zone.to_offset(at).seconds() / 60)
    })
}

/// The list child that draws the row `row`, past the day headings.
pub(crate) fn list_child(pane: &FinishedPane, row: usize) -> usize {
    let zone = TimeZone::system();
    let groups = pane
        .rows()
        .unwrap_or_default()
        .iter()
        .map(|row| group_of(row.at, &zone));

    child_of_row(groups, row)
}

fn list_row(
    index: usize,
    row: &FinishedRow,
    pane: &FinishedPane,
    theme: &Theme,
    on_select: &OnSelect,
) -> impl IntoElement + use<> {
    let ws = row.ws.clone();
    let query = pane.query();
    let picked = pane.selected() == Some(row.ws.as_str());
    let on_select = Rc::clone(on_select);
    let title = row.title.clone().unwrap_or_else(|| row.ws.clone());
    let repos = if row.repos.is_empty() {
        "repo not recorded".to_owned()
    } else {
        row.repos.join(", ")
    };
    let priority = row.priority.as_deref().map(|name| {
        let mark = priority_named(name);
        let icon = Icon::new(mark.icon)
            .with_size(px(f32::from(size::PRIORITY_ICON)))
            .text_color(paint(theme, Some(mark.ink)));
        let label = format!("{} priority", mark.name);

        Tooltip::new(
            gpui::SharedString::from(format!("finished-priority-{index}")),
            label,
            div().flex_none().child(icon),
            theme,
        )
    });
    let part = |token: Token, value: String| {
        div()
            .text_color(paint(theme, Some(token)))
            .child(marked(value, query))
    };
    let gap = px(f32::from(space::S6));

    div()
        .flex()
        .flex_col()
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S6)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(gap)
                .children(
                    row.item
                        .clone()
                        .map(|ticket| part(Token::InkMuted, ticket).flex_none()),
                )
                .children(priority)
                .child(
                    part(Token::InkBright, title)
                        .typeset(text::LABEL_STRONG)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(gap)
                .child(part(Token::InkMuted, repos).flex_1().min_w_0().truncate())
                .child(
                    ink(
                        Token::InkMuted,
                        row_age(row.at, status_bar::epoch_ms()),
                        theme,
                    )
                    .flex_none(),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(gap)
                .child(
                    part(Token::Ink, row.ended.clone())
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .children(row.release.as_ref().map(|release| {
                    let (words, token) = finished_release::words(release);

                    ink(token, words, theme)
                        .max_w(relative(0.6))
                        .min_w_0()
                        .truncate()
                })),
        )
        .children(
            found_elsewhere(query, row)
                .map(|found| part(Token::InkMuted, found.to_owned()).truncate()),
        )
        .id(("finished-row", index))
        .clickable_unless(picked, theme)
        .on_press(FINISHED_SELECT, move |_, window, cx| {
            on_select(&ws, window, cx);
        })
        .bg(paint(
            theme,
            Some(if picked { Token::Selected } else { Token::Deck }),
        ))
}

/// A target that is neither a web address nor an absolute path is only named.
fn link(id: String, link: &FinishedLink, theme: &Theme) -> gpui::AnyElement {
    let target = link.target.clone();
    if link_target(&target).is_none() {
        return ink(Token::InkMuted, link.label.clone(), theme).into_any_element();
    }

    ink(Token::InkBright, link.label.clone(), theme)
        .underline()
        .id(gpui::SharedString::from(id))
        .clickable(theme)
        .on_press(FINISHED_LINK, move |_, _, cx| match link_target(&target) {
            Some(LinkTarget::Web(url)) => cx.open_url(url),
            Some(LinkTarget::File(path)) => {
                if let Err(error) = open_link(path) {
                    log::warn!("finished: {error}");
                }
            }
            None => {}
        })
        .into_any_element()
}

/// A follow-up's ticket opens its page where the page is known.
fn left_row(at: usize, left: &FinishedLeft, theme: &Theme) -> Div {
    let row = div().flex().items_start().gap(px(f32::from(space::S8)));

    match (&left.id, &left.url) {
        (Some(id), Some(url)) => {
            let ticket = FinishedLink {
                label: id.clone(),
                target: url.clone(),
            };

            row.child(link(format!("finished-left-{at}"), &ticket, theme))
                .children(
                    left.text
                        .clone()
                        .map(|text| ink(Token::Ink, text, theme).flex_1().min_w_0()),
                )
        }
        _ => row.child(ink(Token::Ink, left_line(left), theme).flex_1().min_w_0()),
    }
}

/// The step's checks, each layer under its name.
fn checks(found: &[FinishedCheck], theme: &Theme) -> Option<Div> {
    let rows = found
        .chunk_by(|one, next| one.layer == next.layer)
        .flat_map(|layer| {
            let head = layer
                .first()
                .and_then(|first| first.layer.clone())
                .map(|name| ink(Token::InkBright, name, theme));

            head.into_iter()
                .chain(layer.iter().map(|one| check_row(one, theme)))
        });

    (!found.is_empty()).then(|| {
        div()
            .flex()
            .flex_col()
            .gap(px(f32::from(space::S4)))
            .children(
                rows.enumerate()
                    .map(|(at, row)| row.id(("finished-check", at))),
            )
    })
}

fn check_row(check: &FinishedCheck, theme: &Theme) -> Div {
    let said = format!("{}: {}", check.command, check.detail);

    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .child(check_icon(
            &check.command,
            size::CHECK_ICON,
            step_list::check_token(if check.passed {
                StepResult::Passed
            } else {
                StepResult::Failed
            }),
            theme,
        ))
        .child(ink(Token::Ink, said, theme).flex_1().min_w_0())
}

fn step(ws: &str, step: &FinishedStep, theme: &Theme) -> Div {
    let (mark, word) = step_state(step.state);
    // a step with no state says so even when it has a reason
    let detail = match (&step.reason, step.state) {
        (Some(reason), Some(_)) => reason.clone(),
        (Some(reason), None) => format!("{word}: {reason}"),
        (None, _) => word.to_owned(),
    };
    let id = format!("finished-{ws}-{}", step.key);
    let body = (!step.body.is_empty()).then(|| {
        div().text_color(paint(theme, Some(Token::Ink))).child(
            TextView::markdown(gpui::SharedString::from(id.clone()), step.body.clone())
                    .selectable(true)
                    // An agent's text names the link, so only the web may be opened from it.
                    .on_link_click(|url, _, _, cx| {
                        if let Some(LinkTarget::Web(url)) = link_target(url) {
                            cx.open_url(url);
                        }
                    }),
        )
    });
    let images = step
        .images
        .iter()
        .filter(|path| matches!(link_target(path), Some(LinkTarget::File(_))))
        .map(|path| {
            img(PathBuf::from(path))
                .max_w_full()
                .max_h(px(f32::from(size::SHOT)))
        });
    let links = step
        .links
        .iter()
        .enumerate()
        .map(|(at, found)| link(format!("{id}-link-{at}"), found, theme));

    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S4)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(f32::from(space::S6)))
                .child(step_list::mark(mark, theme))
                .child(
                    ink(Token::InkBright, step.label.clone(), theme)
                        .flex_none()
                        .w(px(f32::from(size::STEP_NAME))),
                )
                .child(ink(Token::InkMuted, detail, theme).flex_1().min_w_0()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S4)))
                .pl(px(f32::from(space::S16)))
                .children(body)
                .children(checks(&step.checks, theme))
                .children(images)
                .children(links),
        )
}

fn column(name: &str, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(f32::from(space::S4)))
        .child(ink(Token::InkBright, name, theme).typeset(text::LABEL_STRONG))
}

fn outcome_token(facts: &FinishedFacts) -> Token {
    match facts.pr_state.as_deref() {
        Some("merged") => Token::StageMerged,
        _ => Token::Ink,
    }
}

/// The button that starts the workspace again, and why it is off.
fn restart_line(summary: &FinishedSummary, theme: &Theme, on_restart: &OnRestart) -> Option<Div> {
    let restart = summary.restart.as_ref()?;
    let act = Rc::clone(on_restart);
    let (ws, at) = (summary.ws.clone(), summary.at);
    let button = Button::new("finished-restart", "Start again", theme)
        .disabled(restart.refused.is_some())
        .on_press(FINISHED_RESTART, move |_, window, cx| {
            act(&ws, at, window, cx);
        });
    let why = restart
        .refused
        .as_deref()
        .map(|why| said(why, theme).min_w_0());

    Some(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .child(button)
            .children(why),
    )
}

/// The title line: ticket, title, priority, how it ended and by whom, its size and the way to its page.
fn title_line(summary: &FinishedSummary, theme: &Theme, on_whole: &OnWhole) -> Div {
    let whole = Rc::clone(on_whole);
    let size = Button::new("finished-size", shipped_size(&summary.facts), theme)
        .variant(Variant::Ghost)
        .on_press(FINISHED_DIFF_OPEN, move |_, window, cx| whole(window, cx));
    let facts = &summary.facts;
    let title = summary.title.clone().unwrap_or_else(|| summary.ws.clone());
    let ended = [outcome_by(facts), Some(when(summary.at))]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
    let page = facts
        .pr_url
        .clone()
        .filter(|url| matches!(link_target(url), Some(LinkTarget::Web(_))))
        .map(|url| {
            Button::new("finished-page", "Open pull request", theme)
                .on_press(FINISHED_LINK, move |_, _, cx| cx.open_url(&url))
        });

    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .children(
            facts
                .item
                .clone()
                .map(|item| ink(Token::InkMuted, item, theme)),
        )
        .child(
            ink(Token::InkBright, title, theme)
                .typeset(text::READING)
                .min_w_0(),
        )
        .children(facts.priority.as_deref().map(|name| {
            let mark = priority_named(name);
            let icon = Icon::new(mark.icon)
                .with_size(px(f32::from(size::PRIORITY_ICON)))
                .text_color(paint(theme, Some(mark.ink)));

            Tooltip::new(
                "finished-title-priority",
                format!("{} priority", mark.name),
                div().flex_none().child(icon),
                theme,
            )
        }))
        .child(ink(outcome_token(facts), outcome_word(summary), theme))
        .child(ink(Token::InkMuted, ended, theme).flex_1())
        .child(size)
        .children(page)
}

/// The always open summary: the outcome, what shipped and what was left.
fn card(summary: &FinishedSummary, theme: &Theme) -> Div {
    let facts = &summary.facts;
    let outcome = column("Outcome", theme)
        .child(ink(outcome_token(facts), outcome_word(summary), theme))
        .children(outcome_by(facts).map(|by| ink(Token::Ink, by, theme)))
        .child(ink(Token::InkMuted, when(summary.at), theme))
        .child(ink(
            Token::InkMuted,
            row_facts(&facts.repos, facts.priority.as_deref()),
            theme,
        ))
        .children(
            facts
                .pr_title
                .clone()
                .map(|title| ink(Token::InkMuted, title, theme)),
        );
    let shipped = column("What shipped", theme)
        .child(ink(Token::Ink, shipped_text(facts), theme))
        .child(ink(Token::InkMuted, shipped_size(facts), theme));
    let left = column("What was left", theme).children(
        left_lines(facts)
            .into_iter()
            .map(|line| ink(Token::Ink, line, theme)),
    );

    div()
        .flex()
        .gap(px(f32::from(space::S16)))
        .p(px(f32::from(space::S12)))
        .border_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(outcome)
        .child(shipped)
        .child(left)
}

/// One turn: its figures, and under the open one its files and the way to read it.
fn turn(index: usize, row: &TurnLogRow, log: &TurnLog, theme: &Theme, on_turn: &OnTurn) -> Div {
    let started = row.at;
    let press = Rc::clone(on_turn);
    let figure = |value: &str, token: Token| ink(token, value, theme).flex_none();
    let head = div()
        .flex()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .child(figure(
            &index.saturating_add(1).to_string(),
            Token::InkMuted,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(ink(Token::Ink, row.prompt.clone(), theme).truncate())
                .children(
                    row.ending
                        .clone()
                        .map(|line| ink(Token::InkMuted, line, theme).truncate()),
                ),
        )
        .child(figure(&row.time, Token::InkMuted))
        .child(figure(&row.context, Token::InkMuted))
        .child(figure(&row.tools, Token::InkMuted))
        .child(figure(
            &row.checks,
            if row.failed {
                step_list::check_token(StepResult::Failed)
            } else {
                Token::InkMuted
            },
        ))
        .child(figure(&row.diff, Token::Ink))
        .id(("finished-turn", index))
        .clickable(theme)
        .on_press(FINISHED_TURN, move |_, window, cx| {
            press(TurnAct::Toggle(started), window, cx);
        });

    div().flex().flex_col().child(head).children(
        log.opened(row.at)
            .map(|open| opened(open, theme, on_turn).pl(px(f32::from(space::S16)))),
    )
}

fn opened(open: OpenTurn<'_>, theme: &Theme, on_turn: &OnTurn) -> Div {
    let body = div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S4)))
        .children(
            open.files
                .into_iter()
                .map(|line| ink(Token::InkMuted, line, theme)),
        );
    if !open.readable || open.text.is_some_and(<[_]>::is_empty) {
        return body.child(ink(Token::InkMuted, TurnLog::gone_line(), theme));
    }
    if let Some(lines) = open.text {
        return body.children(
            lines
                .iter()
                .map(|line| ink(Token::Ink, line.clone(), theme).min_h(px(f32::from(space::S8)))),
        );
    }
    if open.reading {
        return body.child(ink(Token::InkMuted, "Reading the turn\u{2026}", theme));
    }
    let press = Rc::clone(on_turn);
    let read = Button::new("finished-turn-read", "Read the whole turn", theme)
        .variant(Variant::Ghost)
        .on_press(FINISHED_TURN_READ, move |_, window, cx| {
            press(TurnAct::Read, window, cx);
        });

    body.child(div().flex().child(read))
}

/// What stands where the diff goes until there is one; why it failed is behind the error icon.
pub(crate) fn waiting_for_diff(pane: &FinishedPane) -> &'static str {
    if pane.diff_failed() {
        "The diff could not be read"
    } else {
        "Reading the diff\u{2026}"
    }
}

/// The files of each layer, with the way to the whole diff.
fn diff_body(body: Div, with: &Folding<'_>) -> Div {
    let (listed, theme, on_whole) = (with.listed, with.theme, &with.on.whole);
    let waiting = waiting_for_diff(with.pane);
    let Some(listed) = listed else {
        return body.child(ink(Token::InkMuted, waiting, theme));
    };
    let whole = Rc::clone(on_whole);
    let open = Button::new("finished-diff-open", "Open the whole diff", theme)
        .on_press(FINISHED_DIFF_OPEN, move |_, window, cx| whole(window, cx));
    let layers = listed.layers.iter().map(|layer| {
        let rows = layer.files.iter().take(FILES_SHOWN).map(|file| {
            div()
                .flex()
                .gap(px(f32::from(space::S8)))
                .child(
                    ink(Token::Ink, file.path.clone(), theme)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(ink(
                    Token::InkMuted,
                    format!("+{} \u{2212}{}", file.added, file.removed),
                    theme,
                ))
        });
        let more = layer.files.len().saturating_sub(FILES_SHOWN);

        div()
            .flex()
            .flex_col()
            .child(ink(Token::InkMuted, layer.label.clone(), theme))
            .children(
                layer
                    .error
                    .clone()
                    .map(|error| ink(Token::Ink, error, theme)),
            )
            .children(rows)
            .children((more > 0).then(|| ink(Token::InkMuted, format!("{more} more"), theme)))
    });

    body.children(listed.note.clone().map(|note| ink(Token::Ink, note, theme)))
        .children(layers)
        .child(div().flex().child(open))
}

/// What the folding sections are drawn with.
struct Folding<'a> {
    pane: &'a FinishedPane,
    listed: Option<&'a Listed>,
    theme: &'a Theme,
    on: &'a Handlers,
}

/// A folding section: its header with a one line digest, and its body while open.
fn fold(section: FinishedSection, summary: &FinishedSummary, with: &Folding<'_>) -> Div {
    let theme = with.theme;
    let open = with.pane.is_open(section);
    let on_fold = Rc::clone(&with.on.fold);
    let files = with
        .listed
        .filter(|_| section == FinishedSection::Diff)
        .and_then(|listed| file_count(&listed.layers))
        .map(|count| match count {
            1 => ", 1 file".to_owned(),
            many => format!(", {many} files"),
        });
    let digest = section.digest(summary, with.pane.turns()) + files.as_deref().unwrap_or_default();
    let chevron = if open {
        Lucide::ChevronDown
    } else {
        Lucide::ChevronRight
    };
    let head = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .py(px(f32::from(space::S6)))
        .child(
            Icon::new(chevron)
                .with_size(px(f32::from(size::ICON)))
                .text_color(paint(theme, Some(Token::InkMuted))),
        )
        .child(ink(Token::InkBright, section.title(), theme).typeset(text::LABEL_STRONG))
        .child(
            ink(Token::InkMuted, digest, theme)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .id(section.title())
        .clickable(theme)
        .on_press(FINISHED_FOLD, move |_, window, cx| {
            on_fold(Some(section), window, cx);
        });

    div()
        .flex()
        .flex_col()
        .border_b_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(head)
        .children(open.then(|| {
            section_body(section, summary, with)
                .pl(px(f32::from(space::S16)))
                .pb(px(f32::from(space::S8)))
        }))
}

fn section_body(section: FinishedSection, summary: &FinishedSummary, with: &Folding<'_>) -> Div {
    let (log, on_turn) = (with.pane.turns(), &with.on.turn);
    let body = div().flex().flex_col().gap(px(f32::from(space::S4)));
    let theme = with.theme;

    match section {
        FinishedSection::Decisions => {
            let now = status_bar::epoch_ms();

            body.children(summary.facts.decisions.iter().map(|one| {
                div()
                    .flex()
                    .items_start()
                    .gap(px(f32::from(space::S16)))
                    .child(ink(Token::Ink, one.what.clone(), theme).flex_1().min_w_0())
                    .child(ink(Token::InkMuted, decided_by(one, now), theme).flex_none())
            }))
        }
        FinishedSection::Left => body.children(
            summary
                .facts
                .left
                .iter()
                .enumerate()
                .map(|(at, one)| left_row(at, one, theme)),
        ),
        FinishedSection::Diff => diff_body(body, with),
        FinishedSection::Cost => body.children(
            cost_rows(&summary.facts)
                .into_iter()
                .chain(total_rows(summary))
                .map(|(name, value)| {
                    div()
                        .flex()
                        .gap(px(f32::from(space::S8)))
                        .child(
                            ink(Token::InkMuted, name, theme)
                                .flex_none()
                                .w(px(f32::from(size::STEP_NAME))),
                        )
                        .child(ink(Token::Ink, value, theme))
                }),
        ),
        FinishedSection::Checks => {
            let local: Vec<FinishedCheck> = local_checks(summary).cloned().collect();

            body.child(ink(Token::Ink, ci_line(&summary.facts), theme))
                .children(checks(&local, theme))
        }
        FinishedSection::Steps => body.gap(px(f32::from(space::S12))).children(
            summary
                .steps
                .iter()
                .map(|found| step(&summary.ws, found, theme)),
        ),
        FinishedSection::Turns => body
            .children(log.gone().map(|line| ink(Token::InkMuted, line, theme)))
            .children(
                log.rows()
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                    .map(|(index, row)| turn(index, row, log, theme, on_turn)),
            ),
    }
}

fn summary(summary: &FinishedSummary, with: &Folding<'_>) -> Div {
    let theme = with.theme;
    let all = Rc::clone(&with.on.fold);
    let label = if with.pane.all_open() {
        "Collapse all"
    } else {
        "Expand all"
    };
    let toggle_all = Button::new("finished-fold-all", label, theme)
        .variant(Variant::Ghost)
        .on_press(FINISHED_FOLD_ALL, move |_, window, cx| {
            all(None, window, cx);
        });

    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S12)))
        .max_w(px(f32::from(size::READING)))
        .child(title_line(summary, theme, &with.on.whole))
        .children(restart_line(summary, theme, &with.on.restart))
        .child(card(summary, theme))
        .children(
            summary
                .release
                .as_ref()
                .map(|release| finished_release::block(release, theme, &with.on.repo)),
        )
        .child(div().flex().child(toggle_all))
        .child(
            div().flex().flex_col().children(
                FinishedSection::ALL
                    .into_iter()
                    .filter(|section| section.shown(summary))
                    .map(|section| fold(section, summary, with)),
            ),
        )
}

/// What heads the list: the way back and the find field.
pub(crate) struct Header<'a> {
    pub(crate) back: IconButton,
    pub(crate) find: &'a Entity<InputState>,
}

fn header(found: Header<'_>, theme: &Theme) -> Div {
    let field = TextField::new(found.find, "", theme)
        .bare()
        .icon(Lucide::Search);

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .child(found.back)
        .child(ink(Token::InkBright, "Finished", theme).typeset(text::LABEL_STRONG))
        .child(div().flex_1().min_w_0().child(field))
}

/// What the screen shows: the pane, and the picked one's changed files once read.
pub(crate) struct Shown<'a> {
    pub(crate) pane: &'a FinishedPane,
    pub(crate) listed: Option<&'a Listed>,
}

pub(crate) fn screen(
    Shown { pane, listed }: Shown<'_>,
    head: Header<'_>,
    scroll: &ScrollHandle,
    theme: &Theme,
    on: &Handlers,
) -> impl IntoElement + use<> {
    for error in pane.errors() {
        lines_view::fault(error);
    }
    let rows = pane.rows();
    let list_note = match rows {
        None if pane.errors().next().is_none() => Some("Reading finished workspaces\u{2026}"),
        Some([]) if !pane.nothing_matches() => Some("No workspace has finished yet"),
        Some(_) => pane.nothing_matches().then_some("Nothing matches."),
        None => None,
    };
    let selected = pane.selected();
    let zone = TimeZone::system();
    let mut heading = "";
    let list = rows
        .unwrap_or_default()
        .iter()
        .enumerate()
        .flat_map(|(index, row)| {
            let group = group_of(row.at, &zone);
            let head = (group != heading).then(|| said(group, theme).into_any_element());

            heading = group;
            head.into_iter()
                .chain([list_row(index, row, pane, theme, &on.select).into_any_element()])
        });
    let reading = || {
        (selected.is_some() && pane.errors().next().is_none())
            .then(|| said("Reading this workspace\u{2026}", theme))
    };
    let with = Folding {
        pane,
        listed,
        theme,
        on,
    };
    let shown = pane
        .summary()
        .map_or_else(reading, |found| Some(summary(found, &with)));

    div()
        .size_full()
        .flex()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(f32::from(size::SIDEBAR)))
                .h_full()
                .border_r_1()
                .border_color(paint(theme, Some(Token::Line)))
                .child(header(head, theme))
                .child(
                    div()
                        .id("finished-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .children(list)
                        .children(list_note.map(|note| said(note, theme))),
                ),
        )
        .child(
            // a new pick starts at the top
            div()
                .id(gpui::SharedString::from(format!(
                    "finished-summary-{}",
                    selected.unwrap_or_default()
                )))
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .p(px(f32::from(space::S12)))
                .children(shown),
        )
}
