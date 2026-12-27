//! An armada's head in the workspace list, and its plate on the rail.
use gpui::{InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _};
use gpui::{div, px, relative, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{ArmadaHead, Theme, Token};

use crate::controls::clickable::Clickable as _;
use crate::count_badge::count_badge;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;

const PAD_X: f32 = 12.0;

fn ink(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

/// Over the armadas, and over what is outside them.
pub(crate) fn label(text_of: &'static str, theme: &Theme) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(PAD_X))
        .pt(px(f32::from(space::S8)))
        .pb(px(f32::from(space::S2)))
        .typeset(text::CAPTION)
        .text_color(ink(theme, Token::InkMuted))
        .child(text_of.to_uppercase())
}

/// The word beside the progress bar; none for an armada running as it should.
fn word(head: &ArmadaHead) -> Option<String> {
    if head.finished() {
        Some("finished".to_owned())
    } else if head.paused {
        Some("paused".to_owned())
    } else {
        (head.stalled > 0).then(|| format!("{} stalled", head.stalled))
    }
}

/// The share of the bar each kind of item takes, landed first.
fn segments(head: &ArmadaHead) -> impl Iterator<Item = (f32, Token)> {
    let total = u16::try_from(head.total).unwrap_or(u16::MAX).max(1);
    let share =
        move |count: usize| f32::from(u16::try_from(count).unwrap_or(u16::MAX)) / f32::from(total);

    [
        (head.landed, Token::StageMerged),
        (head.pr_open, Token::StageMergeable),
        (head.running, Token::StatusRunning),
        (head.stalled, Token::StatusFailed),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(move |(count, token)| (share(count), token))
}

fn badge(icon: Lucide, token: Token, count: usize, theme: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .child(
            Icon::new(icon)
                .with_size(px(f32::from(size::ICON)))
                .text_color(ink(theme, token)),
        )
        .child(count_badge(count).text_color(ink(theme, Token::InkBright)))
}

/// Without its click.
pub(crate) fn head(
    head: &ArmadaHead,
    open: bool,
    needs_you: usize,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let chevron = if open {
        Lucide::ChevronDown
    } else {
        Lucide::ChevronRight
    };
    let muted = ink(theme, Token::InkMuted);
    let title = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .typeset(text::LABEL_STRONG)
                .text_color(ink(theme, Token::InkBright))
                .child(head.name.clone()),
        )
        .children(
            (needs_you > 0).then(|| badge(Lucide::Flag, Token::StatusAttention, needs_you, theme)),
        )
        .children((head.stalled > 0).then(|| {
            badge(
                Lucide::OctagonAlert,
                Token::StatusFailed,
                head.stalled,
                theme,
            )
        }))
        .child(
            div()
                .flex_none()
                .typeset(text::CAPTION)
                .text_color(muted)
                .child(format!("{}/{}", head.landed, head.total)),
        );
    let bar = segments(head).fold(
        div()
            .flex()
            .flex_1()
            .h(px(f32::from(size::BAR)))
            .overflow_hidden()
            .rounded(px(f32::from(radius::CONTROL)))
            .bg(ink(theme, Token::Line)),
        |bar, (share, token)| bar.child(div().h_full().w(relative(share)).bg(ink(theme, token))),
    );
    let progress = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .child(bar)
        .children(word(head).map(|word| {
            div()
                .flex_none()
                .typeset(text::CAPTION)
                .text_color(muted)
                .child(word)
        }));
    let name = head.name.clone();

    div()
        .id(SharedString::from(format!("armada-{}", head.name)))
        .debug_selector(move || format!("armada-{name}"))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(PAD_X))
        .py(px(f32::from(space::S6)))
        .rounded(px(f32::from(radius::PANE)))
        .bg(ink(theme, Token::Deck))
        .clickable(theme)
        .child(
            Icon::new(chevron)
                .with_size(px(f32::from(size::ICON)))
                .text_color(muted),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(f32::from(space::S4)))
                .child(title)
                .child(progress),
        )
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{ArmadaHead, Token};

    use super::{segments, word};

    #[test]
    fn a_head_words_why_it_stands_and_splits_its_bar_by_state() {
        let running = ArmadaHead {
            total: 8,
            landed: 2,
            running: 4,
            ..ArmadaHead::default()
        };
        let paused = ArmadaHead {
            paused: true,
            stalled: 1,
            ..running.clone()
        };
        let finished = ArmadaHead {
            landed: 8,
            running: 0,
            ..paused.clone()
        };

        assert_eq!(word(&running), None);
        assert_eq!(word(&paused).as_deref(), Some("paused"));
        assert_eq!(word(&finished).as_deref(), Some("finished"));
        assert_eq!(
            segments(&running).collect::<Vec<_>>(),
            [(0.25, Token::StageMerged), (0.5, Token::StatusRunning)]
        );
    }
}
