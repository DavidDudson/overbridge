use ob_termtext::{Color, colorize, fit, text_width};

/// Across all of a row's decorators.
pub const MAX_BADGES: usize = 4;

/// Badges are cut to no narrower than this before the text beside them gives way.
const MIN_BADGE_COLS: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge {
    pub text: String,
    pub color: Option<Color>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badged {
    pub text: String,
    pub badges: Vec<Badge>,
    pub pad: String,
}

fn wanted(badges: &[Badge]) -> usize {
    badges.iter().enumerate().fold(0, |sum, (at, badge)| {
        sum.saturating_add(usize::from(at > 0))
            .saturating_add(text_width(&badge.text))
    })
}

/// A short room cuts the badges first, down to a few columns, then the text.
#[must_use]
pub fn fit_with_badges(text: &str, badges: &[Badge], room: usize) -> Badged {
    let text_cols = text_width(text);
    let spare = room.saturating_sub(text_cols).saturating_sub(1);
    let badge_cols = wanted(badges)
        .min(MIN_BADGE_COLS.max(spare))
        .min(room.saturating_sub(1));
    let fitted = if text_cols.saturating_add(1).saturating_add(badge_cols) <= room {
        text.to_owned()
    } else {
        fit(text, room.saturating_sub(badge_cols).saturating_sub(1))
    };
    let mut kept: Vec<Badge> = Vec::new();
    let mut used = 0_usize;

    for badge in badges {
        let gap = usize::from(!kept.is_empty());
        let left = badge_cols.saturating_sub(used).saturating_sub(gap);

        if left == 0 {
            break;
        }
        let cut = if text_width(&badge.text) <= left {
            badge.text.clone()
        } else {
            fit(&badge.text, left).trim_end().to_owned()
        };

        if cut.is_empty() {
            break;
        }
        used = used.saturating_add(gap).saturating_add(text_width(&cut));
        let whole = cut == badge.text;
        kept.push(Badge {
            text: cut,
            color: badge.color,
        });

        if !whole {
            break;
        }
    }
    let beside = if kept.is_empty() {
        0
    } else {
        used.saturating_add(1)
    };
    let shown = text_width(&fitted).saturating_add(beside);

    Badged {
        text: fitted,
        badges: kept,
        pad: " ".repeat(room.saturating_sub(shown)),
    }
}

/// Led by a space; "" with none.
#[must_use]
pub fn plain_badges(badges: &[Badge]) -> String {
    joined(badges, |badge| badge.text.clone())
}

/// Led by a space; "" with none.
#[must_use]
pub fn painted_badges(badges: &[Badge]) -> String {
    joined(badges, |badge| {
        badge
            .color
            .map_or_else(|| badge.text.clone(), |color| colorize(&badge.text, color))
    })
}

fn joined(badges: &[Badge], show: impl Fn(&Badge) -> String) -> String {
    if badges.is_empty() {
        return String::new();
    }

    format!(" {}", badges.iter().map(show).collect::<Vec<_>>().join(" "))
}
