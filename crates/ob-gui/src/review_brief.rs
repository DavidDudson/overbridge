//! The agent's account of the change, folded or open over the review diff.

use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::lines_view;
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use ob_gui_api::Token;
use ob_gui_api::control_ids::{REVIEW_BRIEF_FOLD, REVIEW_KEY_CHANGE};
use ob_gui_api::metrics::space;
use ob_gui_views::ViewLine;

use super::{BENEATH, Shell};

/// Its rows are direct children, so the key change under the cursor is row `lines + at + 2`.
pub(super) fn review_brief(this: &mut Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let brief = this
        .tabs
        .held()
        .brief(crate::providers::PROVIDERS.vocabulary())?;
    let folded = this.reviews.brief_folded;
    let gap = px(f32::from(space::S8));
    let mark = if folded { "\u{25b8}" } else { "\u{25be}" };
    let head = div()
        .id("review-brief-head")
        .flex_none()
        .px(gap)
        .child(format!("{mark} {}", brief.status))
        .clickable(&this.launched.theme)
        .on_press(
            REVIEW_BRIEF_FOLD,
            cx.listener(|shell, _: &ClickEvent, _, cx| {
                shell.reviews.brief_folded = !shell.reviews.brief_folded;
                cx.notify();
            }),
        );
    // dense rows: the header shares the column with the diff it is about
    let row = |line: ViewLine| {
        let drawn = if lines_view::kept_off(&line) {
            div()
        } else {
            lines_view::bare(&line, &this.launched.theme).px(gap)
        };
        let drawn = if line.selected {
            drawn.bg(paint(&this.launched.theme, Some(Token::Selected)))
        } else {
            drawn
        };
        drawn.flex_none()
    };
    let brief = if folded { brief.folded() } else { brief };
    let (lines, changes) = (brief.lines, brief.changes);
    let title = (!changes.is_empty())
        .then(|| row(ViewLine::plain("Key changes", Token::InkBright)).into_any_element());
    let lines = lines.into_iter().map(|line| row(line).into_any_element());
    let changes = changes.into_iter().enumerate().map(|(at, line)| {
        row(line)
            .id(("review-change", at))
            .clickable(&this.launched.theme)
            .on_press(
                REVIEW_KEY_CHANGE,
                cx.listener(move |shell, _: &ClickEvent, _, cx| {
                    shell.tabs.held().pick_change(at);
                    cx.notify();
                }),
            )
            .into_any_element()
    });

    Some(
        div()
            .id("review-brief")
            .flex_none()
            .max_h(relative(BENEATH))
            .overflow_y_scroll()
            .track_scroll(&this.reviews.brief_scroll)
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(paint(&this.launched.theme, Some(Token::Line)))
            .child(head)
            .children(lines)
            .children(title)
            .children(changes)
            .into_any_element(),
    )
}
