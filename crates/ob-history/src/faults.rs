//! `--by errors` and `--by skills` text (`errorLine` of `src/engine-error-stats.ts`, `topSkillTokens` of `src/history-report.ts`).

use serde_json::Value;

use crate::num::js_str;
use crate::report::{cut, field, format_tokens, format_usd, pad_end, pad_start, text};
use crate::repos::locale_compare;
use crate::summary::{SkillCost, Summary};

/// Minutes, hours or days since `ms` ago, as the error table prints it.
pub(crate) fn ago_text(ms: f64) -> String {
    let minutes = (ms / 60_000.0).floor().max(0.0);
    if minutes < 60.0 {
        format!("{}m", js_str(minutes))
    } else if minutes < 1440.0 {
        format!("{}h", js_str((minutes / 60.0).floor()))
    } else {
        format!("{}d", js_str((minutes / 1440.0).floor()))
    }
}

/// One table row of `--by errors`: component, count, workspaces, last seen, message.
fn error_line(row: &Value, now: f64) -> String {
    let workspaces = row
        .get("workspaces")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let component = cut(text(row, "component"), 16);
    let message = cut(text(row, "message"), 80);
    format!(
        "{} {} {}  last {}  {}",
        pad_end(&component, 16),
        pad_start(&format!("{}x", js_str(field(row, "count"))), 7),
        pad_start(&format!("{workspaces} ws"), 6),
        pad_start(&ago_text(now - field(row, "lastAt")), 3),
        message
    )
}

/// The error rows as text lines.
#[must_use]
pub(crate) fn error_lines(rows: &[Value], now: f64) -> Vec<String> {
    rows.iter().map(|rec| error_line(rec, now)).collect()
}

/// The skills of a summary by tokens, biggest first, then by name.
#[must_use]
pub(crate) fn top_skills(string: &Summary) -> Vec<(&str, &SkillCost)> {
    let mut list: Vec<(&str, &SkillCost)> = string.skill_tokens.iter().collect();
    list.sort_by(|first, second| {
        second
            .1
            .tokens
            .total_cmp(&first.1.tokens)
            .then_with(|| locale_compare(first.0, second.0))
    });
    list
}

/// One line of `--by skills`.
#[must_use]
pub(crate) fn skill_line(name: &str, key: &SkillCost) -> String {
    let cost = if key.priced > 0.0 {
        format_usd(Some(key.usd))
    } else {
        "n/a".to_owned()
    };
    format!(
        "{} {} turns {} tokens, output {}, cost {cost}",
        pad_end(name, 30),
        pad_start(&js_str(key.turns), 4),
        pad_start(&format_tokens(key.tokens), 8),
        format_tokens(key.output)
    )
}
