//! The text the user reads: the agent's words escaped and labelled, then the diff the patch makes.

use ob_fs::{f64_from_i64, i64_from_f64};

use crate::store::Proposal;

/// JavaScript's `Math.round`: halves go up.
fn js_round(value: f64) -> f64 {
    (value + 0.5).floor()
}

/// How long ago: seconds under 90, minutes under 90 minutes, else hours; a time in the future is `0s`.
pub(crate) fn age_text(ms: i64) -> String {
    let seconds = js_round(f64_from_i64(ms) / 1000.0).max(0.0);

    if seconds < 90.0 {
        format!("{}s", i64_from_f64(seconds))
    } else if seconds < 5400.0 {
        format!("{}m", i64_from_f64(js_round(seconds / 60.0)))
    } else {
        format!("{}h", i64_from_f64(js_round(seconds / 3600.0)))
    }
}

const fn is_escaped(code: u32) -> bool {
    matches!(
        code,
        0..=8 | 0x0b..=0x1f | 0x7f..=0x9f | 0x2028 | 0x2029 | 0x202a..=0x202e | 0x2066..=0x2069
    )
}

/// Control and direction characters other than newline and tab, written as escapes, so text from an agent cannot move the cursor or fake a line.
pub(crate) fn plain_text(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if is_escaped(u32::from(ch)) {
                format!("\\u{:04x}", u32::from(ch))
            } else {
                ch.to_string()
            }
        })
        .collect()
}

/// The first `limit` UTF-16 units of `text`: lengths here are the ones the stored text was written to.
pub(crate) fn first_units(text: &str, limit: usize) -> String {
    let mut used = 0_usize;

    text.chars()
        .take_while(|ch| {
            used = used.saturating_add(ch.len_utf16());
            used <= limit
        })
        .collect()
}

/// One row of `guard ls`.
pub(crate) fn line(found: &Proposal, now_ms: i64) -> String {
    let age = age_text(now_ms.saturating_sub(i64_from_f64(found.created_at)));
    let why = plain_text(&found.why);
    let first = why.split('\n').next().unwrap_or_default();

    format!(
        "{}  {:<8}  {}  {}  {}",
        first_units(&found.id, 8),
        found.status.word(),
        found.ws,
        age,
        first_units(first, 80)
    )
}

/// The proposal as the user reads it.
pub(crate) fn describe(found: &Proposal, shown: Option<&str>, now_ms: i64) -> Vec<String> {
    let age = age_text(now_ms.saturating_sub(i64_from_f64(found.created_at)));
    let drafted = found
        .drafted_by
        .as_deref()
        .filter(|name| !name.is_empty())
        .map_or_else(String::new, |name| {
            format!(", patch drafted by {}", plain_text(name))
        });
    let mut rows = vec![
        format!("proposal   {}", found.id),
        format!("from       {}, {age} ago", plain_text(&found.ws)),
        format!("status     {}{drafted}", found.status.word()),
        "reason (written by the agent, not verified):".to_owned(),
    ];

    rows.extend(
        plain_text(&found.why)
            .split('\n')
            .map(|text| format!("  {text}")),
    );
    match shown {
        None => rows.push(
            "no patch yet. An admin workspace drafts it with `overbridge guard draft`".to_owned(),
        ),
        Some(diff) => {
            rows.push("diff of the root config.yml this makes:".to_owned());
            rows.extend(plain_text(diff).split('\n').map(str::to_owned));
        }
    }

    rows
}

#[cfg(test)]
mod tests {
    use super::age_text;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case(-5_000, "0s")]
    #[case(89_499, "89s")]
    #[case(89_500, "2m")]
    #[case(5_399_499, "90m")]
    #[case(5_399_500, "2h")]
    #[case(5_400_000, "2h")]
    fn ages_switch_unit_at_the_documented_points(#[case] ms: i64, #[case] want: &str) {
        assert_eq!(age_text(ms), want);
    }
}
