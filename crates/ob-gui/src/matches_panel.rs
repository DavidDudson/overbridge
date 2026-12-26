//! The levels and matches panel: draws what `ob_gui_views::Matches` holds, with a button for each answer.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Rgba,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative, rgb,
};
use ob_gui_api::metrics::space;
use ob_gui_api::{Theme, Token};
use ob_gui_views::{GuessLine, LEVELS, LevelLine, Matches};

use crate::controls::button::{Button, Variant};

pub(crate) fn matches_panel(
    matches: Matches,
    width: Option<f32>,
    theme: &Theme,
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

                Button::new(format!("matches-{label}-{index}"), label, theme)
                    .variant(Variant::Secondary)
                    .on_click(move |_, window, cx| answer(&guess, link, window, cx))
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
        .child(level_row(
            &LevelLine {
                graph: "In the graph",
                jira: "Jira",
                github: "GitHub",
            },
            ink(Token::InkMuted),
        ))
        .children(LEVELS.iter().map(|level| level_row(level, ink(Token::Ink))))
        .child(line(format!("{count} to check"), Token::InkMuted))
        .children(guesses)
        .child(line("Same ticket".to_owned(), Token::InkBright))
        .children(joined)
        .into_any_element()
}

/// One row of the level table: the graph's word, then what each tracker calls it.
fn level_row(level: &LevelLine, ink: Rgba) -> impl IntoElement {
    let cell = |text: &'static str, share: f32| {
        div().flex_basis(relative(share)).min_w(px(0.0)).child(text)
    };

    div()
        .flex()
        .flex_none()
        .gap(px(f32::from(space::S6)))
        .text_color(ink)
        .child(cell(level.graph, 0.26))
        .child(cell(level.jira, 0.32))
        .child(cell(level.github, 0.42))
}
