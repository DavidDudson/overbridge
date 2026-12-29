//! `history --by gh`: what each caller spent of GitHub's budgets, folded from `<meta>/gh-spend`.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::report::{pad_end, pad_start};
use crate::store::Logs;

/// One caller's spend of one resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    caller: String,
    resource: String,
    requests: u64,
    points: u64,
}

/// The rows of `lines` stamped at or after `since` (epoch ms), most points first. A torn or foreign line is skipped.
fn fold(lines: &[u8], since: f64) -> Vec<Row> {
    let mut held: BTreeMap<(String, String), (u64, u64)> = BTreeMap::new();

    for line in String::from_utf8_lossy(lines).lines() {
        let Some((key, requests, points)) = entry(line, since) else {
            continue;
        };
        let sum = held.entry(key).or_default();

        sum.0 = sum.0.saturating_add(requests);
        sum.1 = sum.1.saturating_add(points);
    }
    let mut rows: Vec<Row> = held
        .into_iter()
        .map(|((caller, resource), (requests, points))| Row {
            caller,
            resource,
            requests,
            points,
        })
        .collect();

    // stable: ties keep the caller and resource order
    rows.sort_by(|first, second| {
        (second.points, second.requests).cmp(&(first.points, first.requests))
    });
    rows
}

fn entry(line: &str, since: f64) -> Option<((String, String), u64, u64)> {
    let row: Value = serde_json::from_str(line).ok()?;
    let text = |key: &str| Some(row.get(key)?.as_str()?.to_owned());

    if row.get("at")?.as_f64()? < since {
        return None;
    }
    Some((
        (text("caller")?, text("resource")?),
        row.get("requests")?.as_u64()?,
        row.get("points")?.as_u64()?,
    ))
}

#[must_use]
pub(crate) fn rows(logs: &dyn Logs, since: f64) -> Vec<Row> {
    fold(&logs.lines("gh-spend", "server"), since)
}

#[must_use]
pub(crate) fn to_json(rows: &[Row]) -> Value {
    rows.iter()
        .map(|row| {
            json!({
                "caller": row.caller,
                "resource": row.resource,
                "requests": row.requests,
                "points": row.points,
            })
        })
        .collect()
}

#[must_use]
pub(crate) fn lines(rows: &[Row]) -> Vec<String> {
    if rows.is_empty() {
        return vec!["no GitHub requests recorded yet".to_owned()];
    }
    let width = rows
        .iter()
        .map(|row| ob_termtext::text_width(&row.caller))
        .fold(6, usize::max);
    let line = |caller: &str, resource: &str, requests: &str, points: &str| {
        format!(
            "{} {} {} {}",
            pad_end(caller, width),
            pad_end(resource, 8),
            pad_start(requests, 9),
            pad_start(points, 7),
        )
    };

    std::iter::once(line("caller", "resource", "requests", "points"))
        .chain(rows.iter().map(|row| {
            line(
                &row.caller,
                &row.resource,
                &row.requests.to_string(),
                &row.points.to_string(),
            )
        }))
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn rows_add_up_by_caller_and_resource_within_the_window() {
        let ledger = concat!(
            r#"{"at":5,"caller":"sweep","resource":"search","requests":9,"points":9}"#,
            "\n",
            r#"{"at":10,"caller":"sweep","resource":"search","requests":1,"points":1}"#,
            "\n",
            r#"{"at":11,"caller":"pr lists","resource":"graphql","requests":2,"points":30}"#,
            "\ntorn",
            "\n",
            r#"{"at":12,"caller":"sweep","resource":"search","requests":2,"points":2}"#,
        );

        assert_eq!(
            lines(&fold(ledger.as_bytes(), 10.0)),
            [
                "caller   resource  requests  points",
                "pr lists graphql          2      30",
                "sweep    search           3       3",
            ]
        );
    }
}
