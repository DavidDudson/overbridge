//! The text of `findings ls` and `findings stats`.

use ob_termtext::{pad_start, text_width};

use crate::cluster::party;
use crate::fields::{number, shown, text, truthy};
use crate::js;
use crate::proof;
use crate::resolve::Resolved;
use crate::stats::{Row, Stats};

const ROW_HEAD: [&str; 9] = [
    "",
    "found",
    "actioned",
    "noise",
    "left",
    "open",
    "overlap",
    "unique",
    "top reasons",
];

/// `Math.round(100 * count / of)`, none when `of` is 0.
const fn percent(count: u64, of: u64) -> Option<u64> {
    count
        .saturating_mul(200)
        .saturating_add(of)
        .checked_div(of.saturating_mul(2))
}

fn shown_percent(value: Option<u64>) -> String {
    value.map_or_else(|| "\u{2014}".to_owned(), |share| format!("{share}%"))
}

fn table(head: &[String], rows: &[Vec<String>]) -> Vec<String> {
    let widths: Vec<usize> = head
        .iter()
        .enumerate()
        .map(|(column, title)| {
            rows.iter()
                .filter_map(|row| row.get(column))
                .map(|cell| text_width(cell))
                .fold(text_width(title), usize::max)
        })
        .collect();
    let line = |cells: &[String]| {
        cells
            .iter()
            .zip(&widths)
            .enumerate()
            .map(|(column, (cell, width))| {
                if column == 0 {
                    ob_termtext::cell(cell, *width)
                } else {
                    pad_start(cell, *width)
                }
            })
            .collect::<Vec<_>>()
            .join("  ")
    };

    std::iter::once(line(head))
        .chain(rows.iter().map(|row| line(row)))
        .collect()
}

fn top_reasons(row: &Row) -> String {
    let mut ranked: Vec<&(String, u64)> = row.by_reason.iter().collect();

    ranked.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    ranked
        .into_iter()
        .take(3)
        .map(|(name, count)| format!("{name} {count}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn row_cells(row: &Row) -> Vec<String> {
    vec![
        row.key.clone(),
        row.findings.to_string(),
        shown_percent(percent(row.actioned, row.decided)),
        shown_percent(percent(row.noise, row.decided)),
        row.left.to_string(),
        row.pending.to_string(),
        shown_percent(percent(row.overlapping, row.findings)),
        shown_percent(percent(row.unique, row.findings)),
        top_reasons(row),
    ]
}

fn titles(head: &[&str]) -> Vec<String> {
    head.iter().map(|title| (*title).to_owned()).collect()
}

fn overlap_lines(stats: &Stats) -> Vec<String> {
    if stats.matrix_sources.len() < 2 {
        return Vec::new();
    }
    let head: Vec<String> = std::iter::once(String::new())
        .chain(stats.matrix_sources.iter().cloned())
        .collect();
    let rows: Vec<Vec<String>> = stats
        .matrix_sources
        .iter()
        .zip(&stats.cells)
        .map(|(source, cells)| {
            std::iter::once(source.clone())
                .chain(cells.iter().map(ToString::to_string))
                .collect()
        })
        .collect();
    let mut out = vec![
        String::new(),
        "Overlap (row: findings of the source; column: how many of them the other source also raised):".to_owned(),
    ];

    out.extend(table(&head, &rows));

    out
}

pub(crate) fn render_stats(stats: &Stats, days: f64) -> String {
    if stats.total == 0 {
        return format!(
            "No review findings recorded in the last {} days. Panels record theirs at review aggregate. Record bots' findings with overbridge findings ingest.",
            js::number_text(days)
        );
    }
    let total = u64::try_from(stats.total).unwrap_or(u64::MAX);
    let cross = u64::try_from(stats.cross_source).unwrap_or(u64::MAX);
    let head = titles(&ROW_HEAD);
    let source_rows: Vec<Vec<String>> = stats.sources.iter().map(row_cells).collect();
    let reviewer_rows: Vec<Vec<String>> = stats.reviewers.iter().map(row_cells).collect();
    let mut out = vec![
        format!(
            "{total} findings in the last {} days. {cross} ({}) were raised by more than one source.",
            js::number_text(days),
            shown_percent(percent(cross, total))
        ),
        String::new(),
        "By source (actioned and noise are shares of decided findings; left = left for the user; open = no decision yet):"
            .to_owned(),
    ];

    out.extend(table(&head, &source_rows));
    out.extend([String::new(), "By reviewer:".to_owned()]);
    out.extend(table(&head, &reviewer_rows));
    out.extend(overlap_lines(stats));
    let several: Vec<String> = stats
        .sets
        .iter()
        .filter(|(key, _)| key.contains('+'))
        .map(|(key, issues)| format!("{key} {issues}"))
        .collect();

    if !several.is_empty() {
        out.extend([
            String::new(),
            format!("Issues raised by several sources: {}.", several.join(", ")),
        ]);
    }

    let dropped = stats
        .sources
        .iter()
        .map(|row| row.duplicates)
        .fold(0, u64::saturating_add);

    if dropped > 0 {
        out.extend([
            String::new(),
            format!("Duplicates the aggregate dropped (counted as overlap, not noise): {dropped}."),
        ]);
    }

    if !stats.reasons.is_empty() {
        let why: Vec<String> = stats
            .reasons
            .iter()
            .map(|(reason, count)| format!("{reason} {count}"))
            .collect();

        out.extend([
            String::new(),
            format!("Why findings were not acted on: {}.", why.join(", ")),
        ]);
    }

    out.join("\n")
}

pub(crate) fn render_finding(found: &Resolved, full: bool) -> String {
    let record = &found.record;
    let decision = found.disposition.as_ref();
    let state = decision.map_or_else(
        || "open".to_owned(),
        |made| {
            if text(made, "outcome") == Some("actioned") {
                "actioned".to_owned()
            } else {
                format!("not-actioned:{}", text(made, "reason").unwrap_or("?"))
            }
        },
    );
    let place = if number(record, "line").is_some_and(truthy) {
        format!("{}:{}", shown(record, "file"), shown(record, "line"))
    } else {
        shown(record, "file")
    };
    let who = if text(record, "source") == Some("other-bot") {
        party(record)
    } else {
        format!("{}/{}", shown(record, "source"), shown(record, "reviewer"))
    };
    let head = format!(
        "{}  {who}  {place}  {}  [{state}]  {}",
        shown(record, "id"),
        shown(record, "severity"),
        shown(record, "summary"),
    );

    let said = if full {
        proof::beside(record, text(record, "recommendation").unwrap_or_default())
    } else {
        proof::of(record)
    };
    let proved = said.map(|said| format!("    {}", said.replace('\n', "\n    ")));

    if !full {
        return std::iter::once(head)
            .chain(proved)
            .collect::<Vec<_>>()
            .join("\n");
    }
    let decided = decision.map(|made| {
        format!(
            "    decision ({}): {}",
            shown(made, "by"),
            shown(made, "note")
        )
    });
    let recommendation = text(record, "recommendation").unwrap_or_default();

    let commits = record.get("sha").map(|_| {
        let fixed = decision
            .filter(|made| made.contains_key("fixSha"))
            .map(|made| format!(", fixed in {}", shown(made, "fixSha")));

        format!(
            "    found in {}{}",
            shown(record, "sha"),
            fixed.unwrap_or_default()
        )
    });

    std::iter::once(head)
        .chain(proved)
        .chain(commits)
        .chain(decided)
        .chain(recommendation.split('\n').map(|row| format!("    {row}")))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_share_rounds_half_up_and_has_no_value_with_nothing_to_divide() {
        let table = [
            (1, 3, Some(33)),
            (2, 3, Some(67)),
            (1, 2, Some(50)),
            (1, 8, Some(13)),
            (0, 5, Some(0)),
            (5, 5, Some(100)),
            (3, 0, None),
        ];

        for (count, of, want) in table {
            assert_eq!(percent(count, of), want, "{count}/{of}");
        }
    }

    #[test]
    fn a_listed_finding_names_another_bot_by_its_login() {
        let record = serde_json::json!({"id": "b-1", "source": "other-bot", "reviewer": "dependabot[bot]", "file": "a.ts", "line": 3, "severity": "nit", "summary": "Bump x"});
        let found = Resolved {
            record: record.as_object().cloned().unwrap_or_default(),
            disposition: None,
        };

        assert_eq!(
            render_finding(&found, false),
            "b-1  dependabot[bot]  a.ts:3  nit  [open]  Bump x"
        );
    }

    #[test]
    fn columns_pad_by_width() {
        let head = titles(&["", "n"]);
        let rows = vec![
            vec!["\u{1f600}".to_owned(), "1".to_owned()],
            vec!["ab".to_owned(), "10".to_owned()],
        ];

        assert_eq!(
            table(&head, &rows),
            vec![
                "     n".to_owned(),
                "\u{1f600}   1".to_owned(),
                "ab  10".to_owned()
            ]
        );
    }
}
