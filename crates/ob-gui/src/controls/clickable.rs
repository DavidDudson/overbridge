//! The one look of a clickable element: the pointer cursor over the hull fill.

use gpui::{InteractiveElement, Styled};
use ob_gui_api::{Theme, Token};

use super::paint;

/// Sets the element's hover style, so it must not set another with `hover`.
pub(crate) trait Clickable: InteractiveElement + Styled {
    fn clickable(self, theme: &Theme) -> Self {
        self.clickable_unless(false, theme)
    }

    /// A `selected` element keeps its own fill under the pointer.
    fn clickable_unless(self, selected: bool, theme: &Theme) -> Self {
        let hull = paint(theme, Some(Token::Hull));
        self.cursor_pointer()
            .hover(move |style| if selected { style } else { style.bg(hull) })
    }
}

impl<E: InteractiveElement + Styled> Clickable for E {}

#[cfg(test)]
mod tests {
    use gpui::{CursorStyle, div};
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_clickable_element_takes_the_pointer_cursor_even_when_selected() {
        let theme = Theme::darcula();

        for selected in [false, true] {
            let mut element = div().clickable_unless(selected, &theme);

            assert_eq!(
                element.style().mouse_cursor,
                Some(CursorStyle::PointingHand),
                "{selected}"
            );
        }
    }
}
