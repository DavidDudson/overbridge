//! The Audit screen: the automation log of every workspace under its filters. `AuditPane` decides what is shown; this only
//! draws it.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::select::SelectEvent;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ob_gui_api::control_ids::{
    AUDIT_ACTION, AUDIT_ALL_TIME, AUDIT_CLEAR, AUDIT_FOLLOW, AUDIT_OLDER, AUDIT_OUTCOME_ALL,
    AUDIT_OUTCOME_DONE, AUDIT_OUTCOME_FAILED, AUDIT_OUTCOME_NO_OP, AUDIT_OUTCOME_SKIPPED,
    AUDIT_WINDOW_ALL, AUDIT_WINDOW_DAY, AUDIT_WINDOW_HOUR, AUDIT_WINDOW_WEEK, AUDIT_WORKSPACE,
    ControlId,
};
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{AuditPane, Goto, PerfWindow};
use ob_proto::gui::{AutomationOutcome, AutomationRow};

use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::controls::select::{self, Select};
use crate::controls::view_header::{Control, OnChoice};
use crate::fonts::Typeset as _;
use crate::overlays::context_menu::{Entry, Item};
use crate::overlays::tooltip;
use crate::{lines_view, status_bar};

/// What the user asked of the screen.
pub(crate) enum Act {
    Window(PerfWindow),
    Outcome(Option<AutomationOutcome>),
    Workspace(Option<String>),
    Action(Option<String>),
    Clear,
    Older,
    Follow(Goto),
}

pub(crate) type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

const OUTCOMES: [(&str, Option<AutomationOutcome>); 5] = [
    ("All", None),
    ("Done", Some(AutomationOutcome::Done)),
    ("Failed", Some(AutomationOutcome::Failed)),
    ("Skipped", Some(AutomationOutcome::Skipped)),
    ("No-op", Some(AutomationOutcome::NoOp)),
];
const WINDOWS: [&str; 4] = ["1 h", "24 h", "7 d", "All"];
const OUTCOME_CONTROLS: [ControlId; 5] = [
    AUDIT_OUTCOME_ALL,
    AUDIT_OUTCOME_DONE,
    AUDIT_OUTCOME_FAILED,
    AUDIT_OUTCOME_SKIPPED,
    AUDIT_OUTCOME_NO_OP,
];
const WINDOW_CONTROLS: [ControlId; 4] = [
    AUDIT_WINDOW_HOUR,
    AUDIT_WINDOW_DAY,
    AUDIT_WINDOW_WEEK,
    AUDIT_WINDOW_ALL,
];
const ALL: &str = "All";

const TIME_W: f32 = 80.0;
const OUTCOME_W: f32 = 88.0;
const ACTION_W: f32 = 180.0;
const TRIGGER_W: f32 = 96.0;
const WS_W: f32 = 200.0;
const TARGET_W: f32 = 160.0;

fn zoned(at_ms: u64, zone: &TimeZone) -> Option<jiff::ZonedDateTime> {
    let at = Timestamp::from_millisecond(i64::try_from(at_ms).ok()?).ok()?;

    Some(at.to_zoned_datetime(zone.clone()))
}

fn format_at(at_ms: u64, format: &str, zone: &TimeZone) -> String {
    zoned(at_ms, zone).map_or_else(String::new, |at| at.strftime(format).to_string())
}

/// The heading of the day `at` falls on, seen from `now`.
fn day(at_ms: u64, now_ms: u64, zone: &TimeZone) -> String {
    let (Some(at), Some(now)) = (zoned(at_ms, zone), zoned(now_ms, zone)) else {
        return String::new();
    };
    if at.date() == now.date() {
        return "Today".to_owned();
    }
    if now
        .date()
        .yesterday()
        .is_ok_and(|yesterday| at.date() == yesterday)
    {
        return "Yesterday".to_owned();
    }

    at.strftime("%-d %b %Y").to_string()
}

/// The time the log is ordered and paged by.
fn started(row: &AutomationRow) -> u64 {
    row.first.unwrap_or(row.at)
}

/// A run of scans also says when it went on.
fn reason(row: &AutomationRow, zone: &TimeZone) -> String {
    match (row.first, row.count) {
        (Some(first), Some(count)) if count > 1 => format!(
            "{} ({}\u{2013}{})",
            row.reason,
            format_at(first, "%H:%M", zone),
            format_at(row.at, "%H:%M", zone),
        ),
        _ => row.reason.clone(),
    }
}

const fn outcome_mark(outcome: AutomationOutcome) -> (&'static str, Token) {
    match outcome {
        AutomationOutcome::Done => ("\u{2713} done", Token::StatusDone),
        AutomationOutcome::Failed => ("\u{2715} failed", Token::StatusFailed),
        AutomationOutcome::Skipped => ("\u{2013} skipped", Token::StatusAttention),
        AutomationOutcome::NoOp => ("\u{b7} no-op", Token::InkMuted),
        AutomationOutcome::Unknown => ("? unknown", Token::InkMuted),
    }
}

fn ink(token: Token, value: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_color(paint(theme, Some(token)))
        .child(value.into())
}

fn cell(width: f32, child: impl IntoElement) -> Div {
    div()
        .flex_none()
        .w(px(width))
        .min_w_0()
        .truncate()
        .child(child)
}

fn link(id: ElementId, label: String, goto: Goto, theme: &Theme, on_act: &OnAct) -> AnyElement {
    let on_act = Rc::clone(on_act);

    ink(Token::StatusRunning, label, theme)
        .id(id)
        .underline()
        .truncate()
        .clickable(theme)
        .on_press(AUDIT_FOLLOW, move |_, window, cx| {
            on_act(Act::Follow(goto.clone()), window, cx);
        })
        .into_any_element()
}

fn entry(
    pane: &AuditPane,
    row: &AutomationRow,
    zone: &TimeZone,
    theme: &Theme,
    on_act: &OnAct,
) -> Div {
    let (word, token) = outcome_mark(row.outcome);
    let body = if row.outcome == AutomationOutcome::NoOp {
        Token::InkMuted
    } else {
        Token::Ink
    };
    let failed = row.outcome == AutomationOutcome::Failed;
    let title = row.ws.as_deref().map(|ws| pane.label(ws));
    let name = row.ws.as_deref().filter(|ws| title != Some(*ws));
    let ws = match title {
        None => ink(Token::InkMuted, "\u{2014}", theme).into_any_element(),
        Some(title) if row.live => link(
            ElementId::Name(format!("audit-ws-{}", row.id).into()),
            title.to_owned(),
            Goto::Workspace(row.ws.clone().unwrap_or_default()),
            theme,
            on_act,
        ),
        Some(title) => {
            ink(Token::InkMuted, format!("{title} \u{b7} removed"), theme).into_any_element()
        }
    };
    let ws = tooltip::over(
        div().min_w_0().truncate().child(ws),
        ElementId::Name(format!("audit-name-{}", row.id).into()),
        name,
        theme,
    );
    let target = match (&row.target, &row.url) {
        (Some(target), Some(url)) => link(
            ElementId::Name(format!("audit-pr-{}", row.id).into()),
            target.clone(),
            Goto::Url(url.clone()),
            theme,
            on_act,
        ),
        (Some(target), None) => ink(body, target.clone(), theme).into_any_element(),
        (None, _) => ink(Token::InkMuted, "\u{2014}", theme).into_any_element(),
    };
    let count = row.count.filter(|count| *count > 1).map(|count| {
        ink(Token::InkBright, format!("\u{d7}{count}"), theme)
            .flex_none()
            .px(px(f32::from(space::S6)))
            .border_1()
            .border_color(paint(theme, Some(Token::Edge)))
            .rounded(px(f32::from(radius::CONTROL)))
    });
    let line = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S12)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .text_color(paint(theme, Some(body)))
        .child(cell(
            TIME_W,
            ink(
                Token::InkMuted,
                format_at(started(row), "%H:%M:%S", zone),
                theme,
            ),
        ))
        .child(cell(OUTCOME_W, ink(token, word, theme)))
        .child(cell(
            ACTION_W,
            div()
                .flex()
                .items_center()
                .gap(px(f32::from(space::S6)))
                .child(row.action.clone())
                .children(count),
        ))
        .child(cell(
            TRIGGER_W,
            ink(Token::InkMuted, row.trigger.clone(), theme),
        ))
        .child(cell(WS_W, ws))
        .child(cell(TARGET_W, target))
        .child(div().flex_1().min_w_0().truncate().child(reason(row, zone)));

    if failed {
        line.bg(paint(theme, Some(Token::FailedGround)))
    } else {
        line
    }
}

type OnPick = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

/// A filter too long for a segmented control, whose choices follow the log.
#[derive(IntoElement)]
struct Filter {
    name: &'static str,
    control: ControlId,
    choices: Vec<String>,
    /// What each choice reads as, in the order of `choices`.
    shown: Vec<String>,
    picked: Option<String>,
    theme: Theme,
    on_pick: OnPick,
}

impl RenderOnce for Filter {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let options: Vec<SharedString> = std::iter::once(format!("{}: {ALL}", self.name))
            .chain(self.shown.iter().cloned())
            .map(SharedString::from)
            .collect();
        let selected = self
            .picked
            .as_ref()
            .and_then(|picked| self.choices.iter().position(|one| one == picked))
            .map_or(0, |at| at.saturating_add(1));
        // the choices are part of the key, so a changed list is a new select
        let key = ElementId::Name(
            format!(
                "audit-{}-{selected}-{}",
                self.name,
                self.shown.join("\u{1f}")
            )
            .into(),
        );
        let (made, on_pick, choices) = (options.clone(), self.on_pick, self.choices);
        let control = self.control;
        let state: Entity<Entity<select::State>> = window.use_keyed_state(key, cx, |window, cx| {
            let state = Select::state(control, &made, selected, window, cx);
            let listed = made.clone();
            cx.subscribe_in(&state, window, move |_, _, event, window, cx| {
                let SelectEvent::Confirm(value) = event;
                let picked = value
                    .as_ref()
                    .and_then(|value| chosen(&listed, &choices, value));
                on_pick(picked, window, cx);
            })
            .detach();

            state
        });
        let state = state.read(cx).clone();

        div()
            .w(px(WS_W))
            .child(Select::new(&state, &options, self.name, &self.theme).inline())
    }
}

/// The choice a select's text stands for; none for its first entry, which is every one.
fn chosen(options: &[SharedString], choices: &[String], value: &str) -> Option<String> {
    let at = options.iter().position(|one| one == value)?;

    choices.get(at.checked_sub(1)?).cloned()
}

/// A select in the row, and its choices as entries in the menu.
fn filter_control(filter: Filter) -> Control {
    let name = Entry::Header(filter.name.into());
    let read = filter
        .choices
        .iter()
        .cloned()
        .zip(filter.shown.iter().cloned());
    let choices = std::iter::once((None, ALL.to_owned()))
        .chain(read.map(|(choice, label)| (Some(choice), label)))
        .map(|(choice, label)| {
            let checked = choice == filter.picked;
            let pick = Rc::clone(&filter.on_pick);
            let item = Item::new(label).checked(checked);
            Entry::Item(item.on_press(filter.control, move |window, cx| {
                pick(choice.clone(), window, cx);
            }))
        });
    let entries = std::iter::once(name).chain(choices).collect();
    Control {
        width: WS_W,
        inline: filter.into_any_element(),
        entries,
    }
}

/// The filters of the header, in the order they stay in the row.
pub(crate) fn controls(pane: &AuditPane, theme: &Theme, on_act: &OnAct) -> Vec<Control> {
    let picked = pane.filters();
    let outcome = OUTCOMES
        .iter()
        .position(|(_, outcome)| *outcome == picked.outcome)
        .unwrap_or_default();
    let window = PerfWindow::ALL
        .iter()
        .position(|one| *one == picked.window)
        .unwrap_or_default();
    let by_ws = Rc::clone(on_act);
    let by_action = Rc::clone(on_act);
    let by_outcome = Rc::clone(on_act);
    let by_window = Rc::clone(on_act);
    let outcome_picked: OnChoice = Rc::new(move |at, window, cx| {
        if let Some((_, outcome)) = OUTCOMES.get(at) {
            by_outcome(Act::Outcome(*outcome), window, cx);
        }
    });
    let window_picked: OnChoice = Rc::new(move |at, window, cx| {
        if let Some(picked) = PerfWindow::ALL.get(at) {
            by_window(Act::Window(*picked), window, cx);
        }
    });

    vec![
        filter_control(Filter {
            name: "Workspace",
            control: AUDIT_WORKSPACE,
            choices: pane.workspaces(),
            shown: pane
                .workspaces()
                .iter()
                .map(|ws| match pane.label(ws) {
                    title if title == ws => ws.clone(),
                    title => format!("{title} ({ws})"),
                })
                .collect(),
            picked: picked.ws.clone(),
            theme: theme.clone(),
            on_pick: Rc::new(move |ws, window, cx| by_ws(Act::Workspace(ws), window, cx)),
        }),
        filter_control(Filter {
            name: "Action",
            control: AUDIT_ACTION,
            choices: pane.actions(),
            shown: pane.actions(),
            picked: picked.action.clone(),
            theme: theme.clone(),
            on_pick: Rc::new(move |action, window, cx| by_action(Act::Action(action), window, cx)),
        }),
        Control::choice(
            ("audit-outcome", &OUTCOME_CONTROLS),
            &OUTCOMES.map(|(label, _)| label),
            outcome,
            theme,
            &outcome_picked,
        ),
        Control::choice(
            ("audit-window", &WINDOW_CONTROLS),
            &WINDOWS,
            window,
            theme,
            &window_picked,
        ),
    ]
}

fn header(theme: &Theme) -> Div {
    let titled = |width: f32, title: &'static str| cell(width, title);

    div()
        .flex()
        .flex_none()
        .gap(px(f32::from(space::S12)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .border_b_1()
        .border_color(paint(theme, Some(Token::Line)))
        .text_color(paint(theme, Some(Token::InkMuted)))
        .child(titled(TIME_W, "Time"))
        .child(titled(OUTCOME_W, "Outcome"))
        .child(titled(ACTION_W, "Action"))
        .child(titled(TRIGGER_W, "Trigger"))
        .child(titled(WS_W, "Workspace"))
        .child(titled(TARGET_W, "Target"))
        .child("Reason")
}

fn centred(title: &'static str, note: &'static str, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S16)))
        .child(ink(Token::InkBright, title, theme))
        .child(ink(Token::InkMuted, note, theme))
}

fn button(
    (id, control): (&'static str, ControlId),
    label: &'static str,
    theme: &Theme,
    on_act: &OnAct,
    act: fn() -> Act,
) -> Button {
    let on_act = Rc::clone(on_act);

    Button::new(id, label, theme).on_press(control, move |_, window, cx| on_act(act(), window, cx))
}

/// The rows under their day, or what stands in for them.
fn body(pane: &AuditPane, theme: &Theme, on_act: &OnAct) -> Vec<AnyElement> {
    let Some(rows) = pane.rows() else {
        return vec![if pane.errors().next().is_some() {
            centred(
                "Audit log unavailable",
                "It is read again when the log changes.",
                theme,
            )
            .into_any_element()
        } else {
            centred("Reading the audit log\u{2026}", "", theme).into_any_element()
        }];
    };
    if rows.is_empty() && pane.filtered() {
        return vec![
            centred(
                "No entries match these filters",
                "Older entries may still match.",
                theme,
            )
            .child(button(
                ("audit-clear", AUDIT_CLEAR),
                "Clear filters",
                theme,
                on_act,
                || Act::Clear,
            ))
            .into_any_element(),
        ];
    }
    // unfiltered still means the default window, which leaves older entries out
    if rows.is_empty() && pane.filters().window != PerfWindow::All {
        return vec![
            centred(
                "Nothing in the last 24 h",
                "Older entries are not shown.",
                theme,
            )
            .child(button(
                ("audit-all", AUDIT_ALL_TIME),
                "Show all time",
                theme,
                on_act,
                || Act::Window(PerfWindow::All),
            ))
            .into_any_element(),
        ];
    }
    if rows.is_empty() {
        return vec![
            centred(
                "Nothing recorded yet",
                "Automated scans, merges, wakes and removals show here.",
                theme,
            )
            .into_any_element(),
        ];
    }
    let (zone, now) = (TimeZone::system(), status_bar::epoch_ms());
    let days: Vec<String> = rows
        .iter()
        .map(|row| day(started(row), now, &zone))
        .collect();
    let older = pane.has_older().then(|| {
        div()
            .flex()
            .justify_center()
            .p(px(f32::from(space::S8)))
            .child(button(
                ("audit-older", AUDIT_OLDER),
                "Load older",
                theme,
                on_act,
                || Act::Older,
            ))
            .into_any_element()
    });

    rows.iter()
        .enumerate()
        .flat_map(|(index, row)| {
            let found = days.get(index);
            let opens = index.checked_sub(1).and_then(|before| days.get(before)) != found;
            let heading = found.filter(|_| opens).map(|label| {
                ink(Token::InkMuted, label.clone(), theme)
                    .typeset(text::LABEL_STRONG)
                    .px(px(f32::from(space::S12)))
                    .pt(px(f32::from(space::S8)))
                    .into_any_element()
            });

            heading.into_iter().chain(std::iter::once(
                entry(pane, row, &zone, theme, on_act).into_any_element(),
            ))
        })
        .chain(older)
        .collect()
}

pub(crate) fn screen(
    pane: &AuditPane,
    scroll: &ScrollHandle,
    theme: &Theme,
    filters: Div,
    on_act: &OnAct,
) -> impl IntoElement + use<> {
    for error in pane.errors() {
        lines_view::fault(error);
    }

    div()
        .size_full()
        .flex()
        .flex_col()
        .typeset(text::LABEL)
        .child(filters)
        .child(header(theme))
        .child(
            div()
                .id("audit-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .children(body(pane, theme, on_act)),
        )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// 2026-01-02 12:00:00 UTC.
    const NOW: u64 = 1_767_355_200_000;
    const DAY_MS: u64 = 86_400_000;

    #[test]
    fn a_titled_choice_picks_its_workspace() {
        let options = ["Workspace: All", "Add dark mode (w1)", "w2"].map(SharedString::from);
        let choices = ["w1".to_owned(), "w2".to_owned()];
        let picked = ["Add dark mode (w1)", "w2", "Workspace: All"]
            .map(|value| chosen(&options, &choices, value));

        assert_eq!(picked, [Some("w1".to_owned()), Some("w2".to_owned()), None]);
    }

    #[test]
    fn a_row_is_headed_by_how_long_ago_its_day_was() {
        let zone = TimeZone::UTC;

        assert_eq!(
            [NOW, NOW - DAY_MS, NOW - 3 * DAY_MS].map(|at| day(at, NOW, &zone)),
            ["Today", "Yesterday", "30 Dec 2025"].map(str::to_owned)
        );
    }

    #[test]
    fn a_run_says_when_it_went_on() {
        let row: AutomationRow = serde_json::from_value(serde_json::json!({
            "id": "a", "at": NOW, "first": NOW - 3_600_000, "count": 3, "trigger": "sweep",
            "action": "sweep", "outcome": "no-op", "reason": "nothing"
        }))
        .expect("a row");

        assert_eq!(reason(&row, &TimeZone::UTC), "nothing (11:00\u{2013}12:00)");
    }
}
