//! How a ticket's status looks: `src/worklist-look.ts` over the PR health looks.

use ob_proto::gui::WorkStatus;
use ob_termtext::Color;

use crate::rank::Ranked;

/// The status glyph and its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    pub icon: &'static str,
    pub color: Color,
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// One braille spinner frame, turning every 100 ms.
fn spinner(now_ms: i64) -> &'static str {
    let frame = usize::try_from(now_ms.div_euclid(100).rem_euclid(10)).unwrap_or(0);

    SPINNER.get(frame).copied().unwrap_or("⠋")
}

const fn health(item: &Ranked) -> Glyph {
    match item.row.status {
        WorkStatus::Blocked => Glyph {
            icon: "\u{f0028}",
            color: Color::Red,
        },
        WorkStatus::Done => Glyph {
            icon: "\u{f05e0}",
            color: Color::Green,
        },
        WorkStatus::InProgress => Glyph {
            icon: "\u{f0996}",
            color: Color::Yellow,
        },
        WorkStatus::Todo | WorkStatus::Unrecognized(_) if item.ready => Glyph {
            icon: "\u{f05e0}",
            color: Color::Green,
        },
        WorkStatus::Todo | WorkStatus::Unrecognized(_) => Glyph {
            icon: "\u{f0766}",
            color: Color::Grey,
        },
    }
}

/// The glyph and colour of a ticket; a spinner turns on one in progress, so the list shows what is moving.
#[must_use]
pub fn status_glyph(item: &Ranked, now_ms: i64) -> Glyph {
    let look = health(item);

    if matches!(item.row.status, WorkStatus::InProgress) {
        Glyph {
            icon: spinner(now_ms),
            ..look
        }
    } else {
        look
    }
}

/// Whether any ticket moves, so the pane redraws on a short tick.
#[must_use]
pub fn work_animated(items: &[Ranked]) -> bool {
    items
        .iter()
        .any(|item| matches!(item.row.status, WorkStatus::InProgress))
}
