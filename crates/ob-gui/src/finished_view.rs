//! The Finished screen: the removed workspaces on the left, the picked one's steps on the right. `FinishedPane` decides what
//! is shown; this only draws it.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, Div, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, div, img, px,
};
use gpui_component::text::TextView;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ob_gui_api::control_ids::{FINISHED_LINK, FINISHED_SELECT};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{StepResult, Theme, Token};
use ob_gui_views::{
    FinishedPane, LinkTarget, age_group, child_of_row, cost_rows, header_lines, link_target,
    row_facts, step_state, total_rows,
};
use ob_proto::gui::{FinishedCheck, FinishedLink, FinishedRow, FinishedStep, FinishedSummary};

use crate::check_icon::check_icon;
use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::requests_host::wall_time;
use crate::worker::open_link;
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

/// Calendar days from `at` to now, in the local zone.
fn days_ago(at: u64, zone: &TimeZone) -> i32 {
    let date = |ms: u64| {
        let ms = i64::try_from(ms).ok()?;

        Some(
            Timestamp::from_millisecond(ms)
                .ok()?
                .to_zoned_datetime(zone.clone())
                .date(),
        )
    };

    date(at)
        .zip(date(status_bar::epoch_ms()))
        .and_then(|(then, now)| Some(then.until(now).ok()?.get_days()))
        .unwrap_or(i32::MAX)
}

/// The list child that draws the row `row`, past the day headings.
pub(crate) fn list_child(pane: &FinishedPane, row: usize) -> usize {
    let zone = TimeZone::system();
    let groups = pane
        .rows()
        .unwrap_or_default()
        .iter()
        .map(|row| age_group(days_ago(row.at, &zone)));

    child_of_row(groups, row)
}

fn list_row(
    index: usize,
    row: &FinishedRow,
    picked: bool,
    theme: &Theme,
    on_select: &OnSelect,
) -> impl IntoElement + use<> {
    let ws = row.ws.clone();
    let on_select = Rc::clone(on_select);
    let title = row.title.clone().unwrap_or_else(|| row.ws.clone());
    let ticket = row.item.clone().unwrap_or_else(|| row.ws.clone());

    div()
        .flex()
        .flex_col()
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S6)))
        .child(
            ink(Token::InkBright, title, theme)
                .typeset(text::LABEL_STRONG)
                .truncate(),
        )
        .child(ink(Token::Ink, row.ended.clone(), theme).truncate())
        .child(
            ink(
                Token::InkMuted,
                row_facts(&row.repos, row.priority.as_deref()),
                theme,
            )
            .truncate(),
        )
        .child(
            ink(
                Token::InkMuted,
                format!("{ticket} · {}", when(row.at)),
                theme,
            )
            .truncate(),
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

pub(crate) fn screen(
    pane: &FinishedPane,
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
        Some([]) => Some("No workspace has finished yet"),
        None | Some(_) => None,
    };
    let selected = pane.selected();
    let zone = TimeZone::system();
    let mut heading = "";
    let list = rows
        .unwrap_or_default()
        .iter()
        .enumerate()
        .flat_map(|(index, row)| {
            let group = age_group(days_ago(row.at, &zone));
            let head = (group != heading).then(|| said(group, theme).into_any_element());

            heading = group;
            head.into_iter().chain([list_row(
                index,
                row,
                selected == Some(row.ws.as_str()),
                theme,
                on_select,
            )
            .into_any_element()])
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
                .id("finished-list")
                .flex_none()
                .w(px(f32::from(size::SIDEBAR)))
                .h_full()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .border_r_1()
                .border_color(paint(theme, Some(Token::Line)))
                .children(list)
                .children(list_note.map(|note| said(note, theme))),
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
