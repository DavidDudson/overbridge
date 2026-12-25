use ob_gui_api::Token;
use ob_proto::gui::{BadgeColor, WorkRow};

use crate::lines::Span;

const PURPLE: u8 = 5;
const CYAN: u8 = 6;

const fn token(color: Option<BadgeColor>) -> Token {
    match color {
        Some(BadgeColor::Red) => Token::StatusFailed,
        Some(BadgeColor::Green) => Token::StatusDone,
        Some(BadgeColor::Yellow) => Token::StatusAttention,
        Some(BadgeColor::Blue) => Token::StatusRunning,
        Some(BadgeColor::Purple) => Token::Ansi(PURPLE),
        Some(BadgeColor::Cyan) => Token::Ansi(CYAN),
        Some(BadgeColor::Grey) => Token::InkMuted,
        Some(BadgeColor::Unknown) | None => Token::Ink,
    }
}

pub(crate) fn field(row: &WorkRow, column: &str) -> Span {
    let text = row
        .decor
        .as_ref()
        .and_then(|decor| decor.fields.get(column))
        .map_or("", String::as_str);

    Span::new(text, Token::Ink)
}

pub(crate) fn badges(row: &WorkRow) -> Vec<Span> {
    row.decor.as_ref().map_or_else(Vec::new, |decor| {
        decor
            .badges
            .iter()
            .map(|badge| Span::new(badge.text.as_str(), token(badge.color)))
            .collect()
    })
}
