use gpui::{AnyElement, Div, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb};
use ob_gui_api::metrics::space;
use ob_gui_api::{Theme, Token};

pub(crate) fn read_label(total: usize, hidden: usize, everything: bool) -> String {
    let files = |count: usize| if count == 1 { "file" } else { "files" };
    if everything {
        return format!("{total} {}", files(total));
    }
    let read = total.saturating_sub(hidden);
    if hidden == 0 {
        format!("{read} {} to read", files(read))
    } else {
        format!(
            "{read} of {total} {} to read, {hidden} hidden",
            files(total)
        )
    }
}

pub(crate) struct Column {
    pub(crate) width: f32,
    pub(crate) count: String,
    pub(crate) files: AnyElement,
}

pub(crate) fn frame(theme: &Theme, header: Div, column: Column, body: AnyElement) -> AnyElement {
    let ink = |token: Token| rgb(theme.color(token).hex());
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .child(header)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .child(
                    div()
                        .w(px(column.width))
                        .flex_none()
                        .h_full()
                        .flex()
                        .flex_col()
                        .border_r_1()
                        .border_color(ink(Token::Line))
                        .child(div().px(px(f32::from(space::S8))).child(column.count))
                        .child(div().flex_1().min_h_0().child(column.files)),
                )
                .child(div().flex_1().min_w_0().h_full().child(body)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::read_label;

    #[test]
    fn the_count_says_what_is_left_to_read_before_and_after_hiding() {
        let cases = [
            ((612, 598, false), "14 of 612 files to read, 598 hidden"),
            ((2, 0, false), "2 files to read"),
            ((1, 0, false), "1 file to read"),
            ((612, 598, true), "612 files"),
        ];

        for ((total, hidden, everything), expect) in cases {
            assert_eq!(read_label(total, hidden, everything), expect);
        }
    }
}
