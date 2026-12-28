//! Text with what a search found in it marked, for any list with a search field.

use gpui::{FontWeight, HighlightStyle, SharedString, StyledText, UnderlineStyle, px};
use ob_gui_api::Query;

pub(crate) fn marked(text: impl Into<SharedString>, query: &Query) -> StyledText {
    let text = text.into();
    let style = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        underline: Some(UnderlineStyle {
            thickness: px(1.0),
            ..UnderlineStyle::default()
        }),
        ..HighlightStyle::default()
    };
    let hits: Vec<_> = query
        .ranges(&text)
        .into_iter()
        .map(|range| (range, style))
        .collect();

    StyledText::new(text).with_highlights(hits)
}
