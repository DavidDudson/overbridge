use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, px, relative, rgb,
};
use ob_gui_api::control_ids::{
    ControlId, WORK_LOOP_ALL, WORK_LOOP_ONE_AT_ONCE, WORK_LOOP_STOP, WORK_LOOP_THREE_AT_ONCE,
    WORK_LOOP_TWO_AT_ONCE, WORK_PICK_OPEN, WORK_PICK_START,
};
use ob_gui_api::metrics::space;
use ob_gui_api::{Theme, Token};
use ob_gui_views::{LoopControl, MOST_AT_ONCE, Mark, Pick, Picks, Span};

use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::segmented_control::SegmentedControl;
use crate::lines_view;

pub(crate) struct PickActions<O, S, N, L, T> {
    pub(crate) open: O,
    pub(crate) start: S,
    pub(crate) loops: LoopActions<N, L, T>,
}

pub(crate) struct LoopActions<N, L, T> {
    pub(crate) at_once: N,
    pub(crate) loop_all: L,
    pub(crate) stop: T,
}

const AT_ONCE_CONTROLS: [ControlId; 3] = [
    WORK_LOOP_ONE_AT_ONCE,
    WORK_LOOP_TWO_AT_ONCE,
    WORK_LOOP_THREE_AT_ONCE,
];
const _: () = assert!(MOST_AT_ONCE == 3, "each count at once needs its id");

/// A failure goes to the error log instead of the card.
fn shown(span: &Span) -> bool {
    let failed = span.mark == Some(Mark::Fault);
    if failed {
        lines_view::fault(span.text.trim_start_matches("! "));
    }
    !failed
}

fn loop_controls(
    heading: Div,
    control: LoopControl,
    theme: &Theme,
    actions: LoopActions<
        impl Fn(u32, &mut Window, &mut App) + 'static,
        impl Fn(&mut Window, &mut App) + 'static,
        impl Fn(&mut Window, &mut App) + 'static,
    >,
) -> Div {
    let LoopActions {
        at_once: choose,
        loop_all,
        stop,
    } = actions;
    match control {
        LoopControl::None => heading,
        LoopControl::Start { at_once, all } => {
            let choices = SegmentedControl::new(
                "work-loop-at-once",
                (1..=MOST_AT_ONCE).map(|most| most.to_string()),
                usize::try_from(at_once.saturating_sub(1)).unwrap_or_default(),
                theme,
            )
            .on_press(&AT_ONCE_CONTROLS, move |index, window, cx| {
                let most = u32::try_from(index).unwrap_or_default().saturating_add(1);
                choose(most, window, cx);
            });
            let button = Button::new("work-loop-all", format!("Loop through all {all}"), theme)
                .on_press(WORK_LOOP_ALL, move |_, window, cx| loop_all(window, cx));

            heading
                .child(
                    div()
                        .text_color(rgb(theme.color(Token::InkMuted).hex()))
                        .child("At once"),
                )
                .child(div().flex_none().child(choices))
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| "work-loop-all".to_owned())
                        .child(button),
                )
        }
        LoopControl::Stop => {
            let button = Button::new("work-loop-stop", "Stop after these", theme)
                .on_press(WORK_LOOP_STOP, move |_, window, cx| stop(window, cx));

            heading.child(div().flex_none().child(button))
        }
    }
}

fn framed() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .px(px(f32::from(space::S6)))
        .py(px(f32::from(space::S6)))
}

fn pick_row(
    index: usize,
    pick: Pick,
    theme: &Theme,
    open: Rc<impl Fn(&str, &mut Window, &mut App) + 'static>,
    start: &Rc<impl Fn(&str, &str, &mut Window, &mut App) + 'static>,
) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let line = paint(Token::Line);
    let key = pick.key.clone();
    let title = div()
        .id(("work-pick", index))
        .w(relative(0.3))
        .flex_none()
        .truncate()
        .clickable(theme)
        .text_color(paint(Token::InkBright))
        .on_press(WORK_PICK_OPEN, move |_, window, cx| open(&key, window, cx))
        .child(pick.title);
    let buttons = pick.start.into_iter().map(|offer| {
        let start = Rc::clone(start);
        let key = pick.key.clone();

        let button = Button::new(
            format!("work-pick-start-{index}-{}", offer.repo),
            offer.label,
            theme,
        )
        .disabled(offer.starting)
        .on_press(WORK_PICK_START, move |_, window, cx| {
            start(&key, &offer.repo, window, cx);
        });

        div()
            .flex_none()
            .debug_selector(move || format!("work-pick-start-{index}"))
            .child(button)
    });

    framed()
        .border_t_1()
        .border_color(line)
        .child(
            div()
                .px(px(f32::from(space::S6)))
                .border_1()
                .border_color(line)
                .text_color(paint(Token::InkBright))
                .child(format!("{}", index.saturating_add(1))),
        )
        .child(div().text_color(paint(Token::InkMuted)).child(pick.id))
        .children(
            pick.priority
                .map(|priority| div().text_color(paint(Token::Ink)).child(priority)),
        )
        .child(title)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(paint(Token::Ink))
                .child(pick.why),
        )
        .children(pick.notes.into_iter().filter(shown).map(|span| {
            div()
                .min_w_0()
                .truncate()
                .text_color(paint(span.token))
                .child(span.text)
        }))
        .children(
            pick.state
                .map(|state| div().text_color(paint(Token::InkMuted)).child(state)),
        )
        .children(buttons)
}

pub(crate) fn work_picks(
    picks: Picks,
    theme: &Theme,
    actions: PickActions<
        impl Fn(&str, &mut Window, &mut App) + 'static,
        impl Fn(&str, &str, &mut Window, &mut App) + 'static,
        impl Fn(u32, &mut Window, &mut App) + 'static,
        impl Fn(&mut Window, &mut App) + 'static,
        impl Fn(&mut Window, &mut App) + 'static,
    >,
) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let open = Rc::new(actions.open);
    let start = Rc::new(actions.start);
    let line = paint(Token::Line);
    let heading = framed()
        .child(
            div()
                .text_color(paint(Token::InkBright))
                .child("Pick up next"),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(paint(Token::InkMuted))
                .child(picks.summary),
        );
    let heading = loop_controls(heading, picks.control, theme, actions.loops);
    let rows = picks
        .picks
        .into_iter()
        .enumerate()
        .map(|(index, pick)| pick_row(index, pick, theme, Rc::clone(&open), &start));

    div()
        .flex()
        .flex_col()
        .flex_none()
        .m(px(f32::from(space::S6)))
        .border_1()
        .border_color(line)
        .child(heading)
        .children(rows)
        .into_any_element()
}
