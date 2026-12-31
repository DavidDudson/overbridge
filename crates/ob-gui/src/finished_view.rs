//! The Finished screen: the removed workspaces on the left, the picked one's steps on the right. `FinishedPane` decides what
//! is shown; this only draws it.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, Div, Entity, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, div, img, px,
};
use gpui_component::input::InputState;
use gpui_component::text::TextView;
use gpui_component::{Icon, Sizable as _};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ob_gui_api::control_ids::{FINISHED_LINK, FINISHED_SELECT};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{StepResult, Theme, Token};
use ob_gui_views::{
    FinishedPane, LinkTarget, child_of_row, cost_rows, day_group, found_elsewhere, header_lines,
    link_target, row_age, step_state, total_rows,
};
use ob_proto::gui::{FinishedCheck, FinishedLink, FinishedRow, FinishedStep, FinishedSummary};

use crate::check_icon::check_icon;
use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::controls::text_field::TextField;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::match_text::marked;
use crate::overlays::tooltip::Tooltip;
use crate::requests_host::wall_time;
use crate::worker::open_link;
use crate::workspace_card::priority_named;
use crate::{lines_view, status_bar, step_list};

pub(crate) type OnSelect = Rc<dyn Fn(&str, &mut Window, &mut App)>;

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
        .child(part(Token::Ink, row.ended.clone()).truncate())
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

fn cost(summary: &FinishedSummary, theme: &Theme) -> Div {
    let figures = cost_rows(&summary.facts)
        .into_iter()
        .chain(total_rows(summary));
    let rows = figures.map(|(name, value)| {
        div()
            .flex()
            .gap(px(f32::from(space::S8)))
            .child(
                ink(Token::InkMuted, name, theme)
                    .flex_none()
                    .w(px(f32::from(size::STEP_NAME))),
            )
            .child(ink(Token::Ink, value, theme))
    });

    div()
        .flex()
        .flex_col()
        .child(ink(Token::InkBright, "Cost", theme).typeset(text::LABEL_STRONG))
        .children(rows)
}

fn summary(summary: &FinishedSummary, theme: &Theme) -> Div {
    let title = summary.title.clone().unwrap_or_else(|| summary.ws.clone());
    let facts = format!("{} · {} · {}", summary.ws, summary.ended, when(summary.at));

    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S12)))
        .max_w(px(f32::from(size::READING)))
        .child(
            div()
                .flex()
                .flex_col()
                .child(ink(Token::InkBright, title, theme).typeset(text::READING))
                .child(ink(Token::InkMuted, facts, theme))
                .children(header_lines(&summary.facts).map(|line| ink(Token::Ink, line, theme)))
                .children(summary.facts.pr_url.clone().map(|url| {
                    let github = FinishedLink {
                        label: "Open on GitHub".to_owned(),
                        target: url,
                    };

                    link(format!("finished-{}-github", summary.ws), &github, theme)
                })),
        )
        .child(cost(summary, theme))
        .children(
            summary
                .steps
                .iter()
                .map(|found| step(&summary.ws, found, theme)),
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

pub(crate) fn screen(
    pane: &FinishedPane,
    head: Header<'_>,
    scroll: &ScrollHandle,
    theme: &Theme,
    on_select: &OnSelect,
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
                .chain([list_row(index, row, pane, theme, on_select).into_any_element()])
        });
    let reading = || {
        (selected.is_some() && pane.errors().next().is_none())
            .then(|| said("Reading the summary\u{2026}", theme))
    };
    let shown = pane
        .summary()
        .map_or_else(reading, |found| Some(summary(found, theme)));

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
