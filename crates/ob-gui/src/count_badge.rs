//! A count beside an icon or a title, at a width no digit changes, so nothing around it moves.

use gpui::{Div, ParentElement as _, Styled as _, div, px};
use ob_gui_api::metrics::{size, text};

use crate::fonts::Typeset as _;

/// The most a badge spells out.
const MOST: usize = 99;

/// The caller gives it its ink, and its ground when it has one.
pub(crate) fn count_badge(count: usize) -> Div {
    div()
        .flex()
        .flex_none()
        .justify_center()
        .min_w(px(f32::from(size::COUNT)))
        .typeset(text::READOUT)
        .child(label(count))
}

fn label(count: usize) -> String {
    if count > MOST {
        format!("{MOST}+")
    } else {
        count.to_string()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _,
        TestAppContext, Window, div, px,
    };
    use pretty_assertions::assert_eq;

    use super::{count_badge, label};

    struct Host;

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            div()
                .flex()
                .flex_col()
                .items_start()
                .child(count_badge(1).debug_selector(|| "one".to_owned()))
                .child(count_badge(8).debug_selector(|| "eight".to_owned()))
                .child(count_badge(11).debug_selector(|| "eleven".to_owned()))
                .child(count_badge(100).debug_selector(|| "over".to_owned()))
        }
    }

    #[gpui::test]
    fn a_badge_is_as_wide_for_one_digit_as_for_99_plus(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (_, cx) = cx.add_window_view(|_, _| Host);

        for count in ["one", "eight", "eleven", "over"] {
            let width = cx.debug_bounds(count).map(|bounds| bounds.size.width);

            assert_eq!(width, Some(px(24.0)), "{count}");
        }
    }

    #[test]
    fn a_count_past_99_reads_99_plus() {
        let cases = [(0, "0"), (8, "8"), (99, "99"), (100, "99+"), (4_000, "99+")];

        for (count, shown) in cases {
            assert_eq!(label(count), shown, "{count}");
        }
    }
}
