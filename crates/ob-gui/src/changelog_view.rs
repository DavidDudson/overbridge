//! Draws the Changelog screen: a switch between its two sides over the pane's lines.

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::{Theme, Token, metrics::size, metrics::space};
use ob_gui_views::{ChangelogPane, ChangelogSide, ViewLine};

use crate::controls::segmented_control::SegmentedControl;
use crate::lines_view;

pub(crate) type OnSide = Rc<dyn Fn(ChangelogSide, &mut Window, &mut App)>;

const SIDES: [(ChangelogSide, &str); 2] = [
    (ChangelogSide::News, "What's new"),
    (ChangelogSide::Technical, "Release notes"),
];

/// The first span is the unseen mark, in a column of its own so every line starts in one place.
fn line(row: &ViewLine, theme: &Theme) -> gpui::Div {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let last = row.spans.len().saturating_sub(1);

    div()
        .flex()
        .flex_none()
        .gap(px(f32::from(space::S8)))
        .min_h(px(f32::from(size::ICON)))
        .children(row.spans.iter().enumerate().map(|(index, span)| {
            let run = div().text_color(paint(span.token)).child(span.text.clone());
            match index {
                0 => run.flex_none().w(px(f32::from(size::ICON))),
                at if at == last => run.flex_1().min_w_0(),
                _ => run.flex_none(),
            }
        }))
}

pub(crate) fn screen(
    pane: &ChangelogPane,
    scroll: &ScrollHandle,
    theme: &Theme,
    on_side: &OnSide,
) -> AnyElement {
    let rows = pane.view();
    let (faults, rows): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|row| row.failure().is_some());
    // beside notes still drawn, a failure shows only behind the error icon
    if !rows.is_empty() {
        faults
            .iter()
            .filter_map(ViewLine::failure)
            .for_each(lines_view::fault);
    }
    let selected = SIDES
        .iter()
        .position(|(side, _)| *side == pane.side())
        .unwrap_or(0);
    let picked = Rc::clone(on_side);
    let switch = SegmentedControl::new(
        "changelog-side",
        SIDES.map(|(_, label)| label),
        selected,
        theme,
    )
    .on_select(move |index, window, cx| {
        if let Some((side, _)) = SIDES.get(index) {
            picked(*side, window, cx);
        }
    });

    div()
        .size_full()
        .flex()
        .flex_col()
        .p(px(f32::from(size::DRAWER_PAD)))
        .gap(px(f32::from(space::S8)))
        .child(div().flex().flex_none().child(switch))
        .children(
            rows.is_empty()
                .then(|| lines_view::wrapped_block(&faults, theme)),
        )
        .child(
            div()
                .id("changelog-lines")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .children(rows.iter().map(|row| line(row, theme))),
        )
        .into_any_element()
}
