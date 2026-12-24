//! The text of `overbridge history --by prs` (`prLines` and `cycleLines` of `src/history-report.ts`).

use serde_json::Value;

use crate::num::{js_str, to_fixed};
use crate::report::{duration, field, pad_end, text};

/// What the text says with no PR row.
pub(crate) const NO_PRS: &str =
    "no PRs linked yet. They appear after `ob stats export` or a workspace removal reads them";

/// `ago(ms)` of the PR views: `n/a` or the duration.
fn span(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_f64)
        .map_or_else(|| "n/a".to_owned(), duration)
}

/// Plain-text lines for the PR rows.
#[must_use]
pub(crate) fn pr_lines(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|path| {
            let cost = path
                .get("costUsd")
                .and_then(Value::as_f64)
                .map_or_else(|| "n/a".to_owned(), |ch| format!("${}", to_fixed(ch, 2)));
            let unpriced = field(path, "unpricedTurns");
            let after_open = path
                .get("commitsAfterOpen")
                .and_then(Value::as_f64)
                .map_or_else(|| "n/a".to_owned(), js_str);
            format!(
                "{}#{} {} {}: {} turns, cost {cost}{}, reruns {}, commits after open {after_open}; open→green {}, green→merge {}, open→merge {}; review wait {}, resolve {}",
                text(path, "repo"),
                js_str(field(path, "number")),
                pad_end(text(path, "state"), 6),
                text(path, "ws"),
                js_str(field(path, "turns")),
                if unpriced > 0.0 { format!(" (+{} unpriced)", js_str(unpriced)) } else { String::new() },
                js_str(field(path, "checkReruns")),
                span(path, "openToGreenMs"),
                span(path, "greenToMergeMs"),
                span(path, "openToMergeMs"),
                span(path, "reviewWaitMs"),
                span(path, "reviewResolveMs"),
            )
        })
        .collect()
}

/// Plain-text lines for the cycle rows.
#[must_use]
pub(crate) fn cycle_lines(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|ch| {
            let items: Vec<&str> = ch
                .get("items")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |first| {
                    first.iter().filter_map(Value::as_str).collect()
                });
            format!(
                "{}{}: created→first commit {}, →PR {}, →merge {}, total {}",
                text(ch, "ws"),
                if items.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", items.join(", "))
                },
                span(ch, "toFirstCommitMs"),
                span(ch, "toPrMs"),
                span(ch, "toMergeMs"),
                span(ch, "totalMs"),
            )
        })
        .collect()
}

/// The `--by prs` text: the PR rows, then the cycle time per item.
#[must_use]
pub(crate) fn text_of(prs: &[Value], cycles: &[Value]) -> String {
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
