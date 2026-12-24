//! `ContextGauge`: how much of a measured, finite amount is gone, as hard segments beside its numbers.

use gpui::{
    App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, px,
    rgb,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use crate::fonts::Typeset as _;

const PANE_SEGMENTS: u8 = 16;
const CARD_SEGMENTS: u8 = 10;
/// A counted gauge with more than this shares segments.
const MOST_SEGMENTS: u8 = 24;
/// The gauge turns to the attention colour above this share of the total.
const HOT_ABOVE_PERCENT: u8 = 70;

/// How many of `segments` are lit, rounded up so one lit segment means "some".
fn lit(used: u64, total: u64, segments: u8) -> u8 {
    if total == 0 {
        return 0;
    }
    let filled = u128::from(used)
        .saturating_mul(u128::from(segments))
        .div_ceil(u128::from(total));
    u8::try_from(filled).map_or(segments, |filled| filled.min(segments))
}

pub(crate) fn hot(used: u64, total: u64) -> bool {
    total != 0
        && u128::from(used).saturating_mul(100)
            > u128::from(total).saturating_mul(u128::from(HOT_ABOVE_PERCENT))
}

#[derive(IntoElement)]
pub(crate) struct ContextGauge {
    used: u64,
    total: u64,
    segments: u8,
    label: SharedString,
    fill: u32,
    outline: u32,
    words: u32,
}

impl ContextGauge {
    /// `label` gives the numbers, and what happens next once the gauge is hot.
    pub(crate) fn new(
        theme: &Theme,
        used: u64,
        total: u64,
        label: impl Into<SharedString>,
    ) -> Self {
        let (fill, words) = if hot(used, total) {
            (Token::StatusAttention, Token::StatusAttention)
        } else {
            (Token::Ink, Token::InkMuted)
        };
        Self {
            used,
            total,
            segments: PANE_SEGMENTS,
            label: label.into(),
            fill: theme.color(fill).hex(),
            outline: theme.color(Token::Edge).hex(),
            words: theme.color(words).hex(),
        }
    }

    /// A count that fills up rather than runs out: one segment for each of `total`, never in the attention colour.
    pub(crate) fn count(mut self, theme: &Theme) -> Self {
        self.segments =
            u8::try_from(self.total).map_or(MOST_SEGMENTS, |all| all.min(MOST_SEGMENTS));
        self.fill = theme.color(Token::Ink).hex();
        self.words = theme.color(Token::InkMuted).hex();
        self
    }

    /// The shorter gauge of a card.
    pub(crate) const fn card(mut self) -> Self {
        self.segments = CARD_SEGMENTS;
        self
    }
}

impl RenderOnce for ContextGauge {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let filled = lit(self.used, self.total, self.segments);
        let segments = div()
            .flex()
            .gap(px(f32::from(space::S2)))
            .children((0..self.segments).map(|index| {
                let segment = div()
                    .w(px(f32::from(size::GAUGE_SEGMENT_WIDTH)))
                    .h(px(f32::from(size::GAUGE_SEGMENT_HEIGHT)))
                    .border_1();
                if index < filled {
                    segment.bg(rgb(self.fill)).border_color(rgb(self.fill))
                } else {
                    segment.border_color(rgb(self.outline))
                }
            }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .typeset(text::READOUT)
            .text_color(rgb(self.words))
            .child(segments)
            .child(self.label)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn segments_round_up_and_turn_hot_above_seventy_percent() {
        // used, total, lit of 16, lit of 10, hot
        let cases = [
            (5, 0, 0, 0, false),
            (0, 200, 0, 0, false),
            (1, 200, 1, 1, false),
            (140, 200, 12, 7, false),
            (141, 200, 12, 8, true),
            (200, 200, 16, 10, true),
            (900, 200, 16, 10, true),
            (u64::MAX, 1, 16, 10, true),
        ];
        let shown = cases.map(|(used, total, ..)| {
            (
                used,
                total,
                lit(used, total, PANE_SEGMENTS),
                lit(used, total, CARD_SEGMENTS),
                hot(used, total),
            )
        });

        assert_eq!(shown, cases);
    }
}
