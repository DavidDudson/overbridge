//! The Repos screen: one row per repo with its main CI, from the facts the status bar shows.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Div, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{CheckResult, MainCi, MainState, Theme, Token};

use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::status_bar;

#[derive(Default)]
pub(crate) struct ReposScreen {
    /// The repo another screen came here for.
    pub(crate) marked: Option<String>,
    pub(crate) scroll: ScrollHandle,
}

/// Where `repo` is drawn: a repo with no main CI takes a row after the others.
pub(crate) fn row_of(mains: &[MainCi], repo: &str) -> usize {
    mains
        .iter()
        .position(|main| main.repo == repo)
        .unwrap_or(mains.len())
}

const fn state_words(state: MainState) -> &'static str {
    match state {
        MainState::Passing => "Passing",
        MainState::Failing => "Failing",
        MainState::Running => "Running",
    }
}

/// The state, then the checks that are not passing, such as `Failing · 2 failed · 1 running`.
fn summary(main: &MainCi) -> String {
    let counted = |result, word| {
        let count = main
            .checks
            .iter()
            .filter(|check| check.result == result)
            .count();
        (count > 0).then(|| format!("{count} {word}"))
    };

    [
        Some(state_words(main.state).to_owned()),
        counted(CheckResult::Failed, "failed"),
        counted(CheckResult::Running, "running"),
        (main.unread > 0).then(|| format!("{} unread", main.unread)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

fn head(main: &MainCi, now: u64) -> String {
    let branch = main.branch.as_deref().unwrap_or("main");
    let commit = main
        .head
        .as_deref()
        .map(|head| format!("{branch} @ {}", head.chars().take(7).collect::<String>()));
    let read = main
        .at
        .map(|at| format!("read {}", status_bar::since(at, now)));

    [Some(commit.unwrap_or_else(|| branch.to_owned())), read]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

fn ink(token: Token, value: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_color(paint(theme, Some(token)))
        .child(value.into())
}

fn line(theme: &Theme, marked: bool) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S16)))
        .py(px(f32::from(space::S8)))
        .bg(paint(
            theme,
            Some(if marked { Token::Selected } else { Token::Deck }),
        ))
}

fn row(main: &MainCi, now: u64, marked: bool, theme: &Theme) -> impl IntoElement + use<> {
    let id = SharedString::from(format!("repos-{}", main.repo));
    let selector = id.clone();
    let url = status_bar::main_url(main).map(str::to_owned);

    line(theme, marked)
        .child(status_bar::main_mark(main.state, theme))
        .child(
            ink(Token::InkBright, main.repo.clone(), theme)
                .typeset(text::LABEL_STRONG)
                .flex_none(),
        )
        .child(ink(Token::Ink, summary(main), theme).flex_none())
        .child(
            ink(Token::InkMuted, head(main, now), theme)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .id(id)
        .debug_selector(move || selector.to_string())
        .when_some(url, |row, url| {
            row.clickable_unless(marked, theme)
                .on_click(move |_, _, cx| cx.open_url(&url))
        })
}

/// The marked repo when it has no row of its own.
fn unlisted(repo: &str, theme: &Theme) -> impl IntoElement + use<> {
    let id = SharedString::from(format!("repos-{repo}"));
    let selector = id.clone();

    line(theme, true)
        .child(
            ink(Token::InkBright, repo.to_owned(), theme)
                .typeset(text::LABEL_STRONG)
                .flex_none(),
        )
        .child(ink(Token::InkMuted, "No current main CI", theme))
        .id(id)
        .debug_selector(move || selector.to_string())
}

pub(crate) fn screen(
    mains: &[MainCi],
    shown: &ReposScreen,
    theme: &Theme,
) -> impl IntoElement + use<> {
    let now = status_bar::epoch_ms();
    let marked = shown.marked.as_deref();
    let rows = mains
        .iter()
        .map(|main| row(main, now, marked == Some(main.repo.as_str()), theme));
    let extra = marked
        .filter(|repo| row_of(mains, repo) == mains.len())
        .map(|repo| unlisted(repo, theme));
    let empty = (mains.is_empty() && marked.is_none())
        .then(|| ink(Token::InkMuted, "No current main CI", theme).p(px(f32::from(space::S16))));

    div()
        .id("repos")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&shown.scroll)
        .bg(paint(theme, Some(Token::Deck)))
        .children(empty)
        .children(rows)
        .children(extra)
}

#[cfg(test)]
mod tests {
    use ob_gui_api::MainCheck;
    use pretty_assertions::assert_eq;

    use super::*;

    fn main_of(state: MainState, results: &[CheckResult]) -> MainCi {
        MainCi {
            repo: "app".to_owned(),
            state,
            branch: None,
            head: Some("4bc95f7afdeadbeef".to_owned()),
            url: None,
            at: Some(600_000),
            checks: results
                .iter()
                .map(|&result| MainCheck {
                    name: "c".to_owned(),
                    workflow: None,
                    result,
                    started_at: None,
                    completed_at: None,
                    url: None,
                })
                .collect(),
            unread: 0,
        }
    }

    #[test]
    fn a_row_says_the_state_the_checks_to_look_at_and_the_commit() {
        use CheckResult::{Failed, Passed, Running};
        let cases = [
            (MainState::Passing, vec![Passed], "Passing"),
            (
                MainState::Failing,
                vec![Failed, Passed, Failed, Running],
                "Failing \u{b7} 2 failed \u{b7} 1 running",
            ),
        ];
        for (state, results, expected) in cases {
            assert_eq!(summary(&main_of(state, &results)), expected);
        }

        let unread = MainCi {
            unread: 3,
            ..main_of(MainState::Failing, &[])
        };
        assert_eq!(summary(&unread), "Failing \u{b7} 3 unread");

        assert_eq!(
            head(&main_of(MainState::Passing, &[]), 780_000),
            "main @ 4bc95f7 \u{b7} read 3m ago"
        );
    }
}
