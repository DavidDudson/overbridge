//! The levels and matches panel: draws what `ob_gui_views::Matches` holds, with a button for each answer.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Rgba,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative, rgb,
};
use gpui_component::input::InputState;
use ob_gui_api::control_ids::{
    ControlId, WORK_LEVELS_CANCEL, WORK_LEVELS_CHANGE, WORK_LEVELS_SAVE, WORK_LINK,
    WORK_NOT_BLOCKED,
};
use ob_gui_api::metrics::space;
use ob_gui_api::{Theme, Token};
use ob_gui_views::{GuessLine, LEVEL_FIELDS, LevelText, Matches};

use crate::controls::button::{Button, Variant};
use crate::controls::text_field::TextField;

/// A button under the level table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LevelsPress {
    Change,
    Save,
    Cancel,
}

impl LevelsPress {
    pub(crate) const fn control(self) -> ControlId {
        match self {
            Self::Change => WORK_LEVELS_CHANGE,
            Self::Save => WORK_LEVELS_SAVE,
            Self::Cancel => WORK_LEVELS_CANCEL,
        }
    }
}

pub(crate) type PressLevels = dyn Fn(LevelsPress, &mut Window, &mut App);

/// The level table's edit state and what its buttons do.
pub(crate) struct LevelsView<'a> {
    /// The fields while the mapping is being edited.
    pub(crate) editing: Option<&'a [Entity<InputState>]>,
    pub(crate) press: Rc<PressLevels>,
}

pub(crate) fn matches_panel(
    matches: Matches,
    width: Option<f32>,
    theme: &Theme,
    levels: &LevelsView<'_>,
    answer: impl Fn(&GuessLine, bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let answer = Rc::new(answer);
    let ink = |token: Token| rgb(theme.color(token).hex());
    let line = |text: String, token: Token| div().flex_none().text_color(ink(token)).child(text);
    let count = matches.guesses.len();

    let guesses = matches
        .guesses
        .into_iter()
        .enumerate()
        .map(|(index, guess)| {
            let button = |label: &'static str, link: bool| {
                let answer = Rc::clone(&answer);
                let guess = guess.clone();
                let control = if link { WORK_LINK } else { WORK_NOT_BLOCKED };

                Button::new(format!("matches-{label}-{index}"), label, theme)
                    .variant(Variant::Secondary)
                    .on_press(control, move |_, window, cx| {
                        answer(&guess, link, window, cx);
                    })
            };

            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(f32::from(space::S6)))
                .child(line(
                    format!("Is {} blocked by {}?", guess.blocked, guess.blocker),
                    Token::InkBright,
                ))
                .child(line(
                    format!(
                        "{} says \"{}\". No one has linked them.",
                        guess.blocked, guess.quote
                    ),
                    Token::InkMuted,
                ))
                .when(!guess.linkable(), |card| {
                    card.child(line(
                        "These two cannot be linked from here.".to_owned(),
                        Token::InkMuted,
                    ))
                })
                .child(
                    div()
                        .flex()
                        .gap(px(f32::from(space::S6)))
                        .when(guess.linkable(), |row| row.child(button("Link them", true)))
                        .child(button("Not blocked", false)),
                )
        });
    let joined = matches.joined.into_iter().map(|ticket| {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(line(format!("{} {}", ticket.key, ticket.title), Token::Ink))
            .children(
                ticket
                    .links
                    .into_iter()
                    .map(|link| line(format!("  same ticket as {link}"), Token::InkMuted)),
            )
    });

    let table = levels_section(&matches.levels, theme, levels);

    div()
        .id("work-matches")
        .flex()
        .flex_col()
        .map(|panel| match width {
            Some(width) => panel.flex_none().w(px(width)),
            None => panel.flex_1(),
        })
        .h_full()
        .overflow_y_scroll()
        .gap(px(f32::from(space::S6)))
        .p(px(f32::from(space::S6)))
        .border_l_1()
        .border_color(ink(Token::Line))
        .child(line("Levels and matches".to_owned(), Token::InkBright))
        .child(table)
        .child(line(format!("{count} to check"), Token::InkMuted))
        .children(guesses)
        .child(line("Same ticket".to_owned(), Token::InkBright))
        .children(joined)
        .into_any_element()
}

/// The level table with its "Change levels" button, or the fields that edit it.
fn levels_section(rows: &[LevelText], theme: &Theme, view: &LevelsView<'_>) -> gpui::Div {
    let ink = |token: Token| rgb(theme.color(token).hex());
    let press = |id: &'static str, label: &'static str, press: LevelsPress, variant: Variant| {
        let pressed = Rc::clone(&view.press);

        Button::new(id, label, theme).variant(variant).on_press(
            press.control(),
            move |_, window, cx| {
                pressed(press, window, cx);
            },
        )
    };
    let buttons = div().flex().flex_none().gap(px(f32::from(space::S6)));

    match view.editing {
        None => {
            level_table(rows, ink(Token::InkMuted), ink(Token::Ink)).child(buttons.child(press(
                "levels-change",
                "Change levels",
                LevelsPress::Change,
                Variant::Secondary,
            )))
        }
        Some(fields) => div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(f32::from(space::S6)))
            .child(
                div()
                    .flex_none()
                    .text_color(ink(Token::InkMuted))
                    .child("Names separated by commas. An empty field keeps the built-in rule."),
            )
            .children(
                fields
                    .iter()
                    .zip(LEVEL_FIELDS)
                    .map(|(state, field)| TextField::new(state, field.label, theme)),
            )
            .child(
                buttons
                    .child(press(
                        "levels-save",
                        "Save",
                        LevelsPress::Save,
                        Variant::Primary,
                    ))
                    .child(press(
                        "levels-cancel",
                        "Cancel",
                        LevelsPress::Cancel,
                        Variant::Secondary,
                    )),
            ),
    }
}

fn level_table(levels: &[LevelText], head: Rgba, ink: Rgba) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(f32::from(space::S6)))
        .child(level_row(["In the graph", "Jira", "GitHub"], head))
        .children(levels.iter().map(|level| {
            level_row(
                [level.graph, level.jira.as_str(), level.github.as_str()],
                ink,
            )
        }))
}

/// One row of the level table: the graph's word, then what each tracker calls it.
fn level_row([graph, jira, github]: [&str; 3], ink: Rgba) -> impl IntoElement {
    let cell = |text: &str, share: f32| {
        div()
            .flex_basis(relative(share))
            .min_w(px(0.0))
            .child(text.to_owned())
    };

    div()
        .flex()
        .flex_none()
        .gap(px(f32::from(space::S6)))
        .text_color(ink)
        .child(cell(graph, 0.26))
        .child(cell(jira, 0.32))
        .child(cell(github, 0.42))
}
