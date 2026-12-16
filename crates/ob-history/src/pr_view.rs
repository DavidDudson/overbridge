//! The text of `overbridge history --by prs` (`prLines` and `cycleLines` of `src/history-report.ts`).

use serde_json::Value;

use crate::num::{js_str, to_fixed};
use crate::report::{duration, field, pad_end, text};

/// What the text says with no PR row.
pub const NO_PRS: &str = "no PRs linked yet: they appear after `overbridge stats export` or a workspace removal reads them";

/// `ago(ms)` of the PR views: `n/a` or the duration.
fn span(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_f64)
        .map_or_else(|| "n/a".to_owned(), duration)
}

/// Plain-text lines for the PR rows.
#[must_use]
pub fn pr_lines(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|p| {
            let cost = p
                .get("costUsd")
                .and_then(Value::as_f64)
                .map_or_else(|| "n/a".to_owned(), |c| format!("${}", to_fixed(c, 2)));
            let unpriced = field(p, "unpricedTurns");
            let after_open = p
                .get("commitsAfterOpen")
                .and_then(Value::as_f64)
                .map_or_else(|| "n/a".to_owned(), js_str);
            format!(
                "{}#{} {} {}: {} turns, cost {cost}{}, reruns {}, commits after open {after_open}; open→green {}, green→merge {}, open→merge {}; review wait {}, resolve {}",
                text(p, "repo"),
                js_str(field(p, "number")),
                pad_end(text(p, "state"), 6),
                text(p, "ws"),
                js_str(field(p, "turns")),
                if unpriced > 0.0 { format!(" (+{} unpriced)", js_str(unpriced)) } else { String::new() },
                js_str(field(p, "checkReruns")),
                span(p, "openToGreenMs"),
                span(p, "greenToMergeMs"),
                span(p, "openToMergeMs"),
                span(p, "reviewWaitMs"),
                span(p, "reviewResolveMs"),
            )
        })
        .collect()
}

/// Plain-text lines for the cycle rows.
#[must_use]
pub fn cycle_lines(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|c| {
            let items: Vec<&str> = c
                .get("items")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |a| a.iter().filter_map(Value::as_str).collect());
            format!(
                "{}{}: created→first commit {}, →PR {}, →merge {}, total {}",
                text(c, "ws"),
                if items.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", items.join(", "))
                },
                span(c, "toFirstCommitMs"),
                span(c, "toPrMs"),
                span(c, "toMergeMs"),
                span(c, "totalMs"),
            )
        })
        .collect()
}

/// The `--by prs` text: the PR rows, then the cycle time per item.
#[must_use]
pub fn text_of(prs: &[Value], cycles: &[Value]) -> String {
    let mut lines = if prs.is_empty() {
        vec![NO_PRS.to_owned()]
    } else {
        pr_lines(prs)
    };
    if !cycles.is_empty() {
        lines.push(String::new());
        lines.push("cycle time per item:".to_owned());
        lines.extend(cycle_lines(cycles));
    }
    lines.join("\n")
}
