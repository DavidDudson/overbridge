//! The mob-review report as markdown: counts, the reviewers, then the findings by severity and file.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// The severities in the order they are shown, with their headings.
const SEVERITIES: [(&str, &str, &str); 3] = [
    ("change-requested", "changeRequested", "Change requested"),
    ("nit", "nit", "Nit"),
    ("future", "future", "Future"),
];

/// What the report is drawn from.
pub(super) struct Report<'a> {
    /// `aggregate.json`.
    pub aggregate: &'a Value,
    /// `plan.json`, or null.
    pub plan: &'a Value,
    /// Finding id to whether it was fixed; a finding with no entry is open.
    pub decided: &'a BTreeMap<String, bool>,
}

/// The findings of an aggregate; an entry that is not an object is not one.
fn findings(aggregate: &Value) -> impl Iterator<Item = &Value> {
    items(aggregate, "findings")
        .iter()
        .filter(|one| one.is_object())
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// A finding's line, written as a number or as text.
fn line_number(finding: &Value) -> u64 {
    finding
        .get("line")
        .and_then(|value| value.as_u64().or_else(|| value.as_str()?.parse().ok()))
        .unwrap_or(0)
}

/// Text on one line, so it cannot end a heading or a table row early.
fn line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn row(cells: &[String]) -> String {
    let cells: Vec<String> = cells
        .iter()
        .map(|cell| line(cell).replace('|', "\\|"))
        .collect();

    format!("| {} |", cells.join(" | "))
}

fn table<const N: usize>(
    head: [&str; N],
    rows: impl IntoIterator<Item = [String; N]>,
) -> Vec<String> {
    [
        row(&head.map(str::to_owned)),
        format!("|{}", " --- |".repeat(N)),
    ]
    .into_iter()
    .chain(rows.into_iter().map(|cells| row(&cells)))
    .collect()
}

impl Report<'_> {
    /// The known severities, then any other a report holds, so no finding is left out. (name, heading)
    fn severities(&self) -> Vec<(&str, &str)> {
        let others: BTreeSet<&str> = findings(self.aggregate)
            .map(|one| text(one, "severity"))
            .filter(|severity| SEVERITIES.iter().all(|(name, _, _)| name != severity))
            .collect();

        SEVERITIES
            .iter()
            .map(|(name, _, title)| (*name, *title))
            .chain(others.into_iter().map(|name| (name, name)))
            .collect()
    }

    fn outcome(&self, finding: &Value) -> &'static str {
        match self.decided.get(text(finding, "id")) {
            Some(true) => "fixed",
            Some(false) => "skipped",
            None => "open",
        }
    }

    fn counts(&self) -> Vec<String> {
        let tally = |wanted: Option<&str>| -> [usize; 4] {
            let outcomes: Vec<&str> = findings(self.aggregate)
                .filter(|one| wanted.is_none_or(|name| text(one, "severity") == name))
                .map(|one| self.outcome(one))
                .collect();
            let of = |wanted: &str| outcomes.iter().filter(|one| **one == wanted).count();

            [outcomes.len(), of("fixed"), of("skipped"), of("open")]
        };
        let cells = |name: &str, [all, fixed, skipped, open]: [usize; 4]| {
            [
                name.to_owned(),
                all.to_string(),
                fixed.to_string(),
                skipped.to_string(),
                open.to_string(),
            ]
        };

        table(
            ["Severity", "Findings", "Fixed", "Skipped", "Open"],
            self.severities()
                .into_iter()
                .map(|(name, title)| cells(title, tally(Some(name))))
                .chain([cells("**Total**", tally(None))]),
        )
    }

    fn reviewers(&self) -> Vec<String> {
        let ran = items(self.aggregate, "tally").iter().map(|one| {
            let [cr, nit, future] = SEVERITIES.map(|(_, key, _)| {
                one.get("kept")
                    .and_then(|kept| kept.get(key))
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    .to_string()
            });
            let status = match text(one, "reason") {
                "" => text(one, "status").to_owned(),
                reason => format!("{} ({reason})", text(one, "status")),
            };

            [text(one, "name").to_owned(), cr, nit, future, status]
        });
        let skipped = items(self.plan, "skipped").iter().map(|one| {
            let none = "—".to_owned();

            [
                text(one, "name").to_owned(),
                none.clone(),
                none.clone(),
                none,
                format!("skipped ({})", text(one, "reason")),
            ]
        });
        let rows: Vec<[String; 5]> = ran.chain(skipped).collect();

        // a report with no tally still has the table it was printed with
        if rows.is_empty() {
            let printed = text(self.aggregate, "table");

            return if printed.is_empty() {
                Vec::new()
            } else {
                vec!["```".to_owned(), printed.to_owned(), "```".to_owned()]
            };
        }

        table(
            ["Reviewer", "Change requested", "Nit", "Future", "Status"],
            rows,
        )
    }

    fn finding(&self, found: &Value) -> Vec<String> {
        let number = line_number(found);
        let mut out = vec![
            String::new(),
            format!("#### Line {number}: {}", line(text(found, "summary"))),
            String::new(),
            [
                self.outcome(found),
                text(found, "persona"),
                text(found, "category"),
            ]
            .join(" · "),
        ];
        for (label, key) in [("Problem", "detail"), ("Suggestion", "suggestion")] {
            let body = text(found, key).trim();

            if !body.is_empty() {
                // on its own lines, so a fence, list or table in it starts a block
                out.extend([
                    String::new(),
                    format!("**{label}:**"),
                    String::new(),
                    body.to_owned(),
                ]);
            }
        }

        out
    }

    fn group(&self, severity: &str, title: &str) -> Vec<String> {
        let mut files: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
        for found in findings(self.aggregate).filter(|one| text(one, "severity") == severity) {
            files.entry(text(found, "file")).or_default().push(found);
        }
        let total: usize = files.values().map(Vec::len).sum();

        if total == 0 {
            return Vec::new();
        }
        let mut out = vec![String::new(), format!("## {title} ({total})")];
        for (file, mut found) in files {
            found.sort_by_key(|one| line_number(one));
            out.extend([String::new(), format!("### `{}`", line(file))]);
            out.extend(found.into_iter().flat_map(|one| self.finding(one)));
        }

        out
    }

    pub(super) fn markdown(&self) -> String {
        let mut out = vec!["# mob-review report".to_owned(), String::new()];
        out.extend(self.counts());
        let reviewers = self.reviewers();

        if !reviewers.is_empty() {
            out.extend([String::new(), "## Reviewers".to_owned(), String::new()]);
            out.extend(reviewers);
        }
        let notes = items(self.aggregate, "notes");

        if !notes.is_empty() {
            out.push(String::new());
            out.extend(
                notes
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|note| format!("- {}", line(note))),
            );
        }
        out.extend(
            self.severities()
                .into_iter()
                .flat_map(|(name, title)| self.group(name, title)),
        );

        out.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn counts_reviewers_and_findings_grouped_by_severity_then_file() {
        let aggregate = json!({
            "findings": [
                {"id": "n", "severity": "nit", "file": "b.rs", "line": 3, "persona": "style", "category": "naming", "summary": "Name", "detail": "Vague.", "suggestion": ""},
                {"id": "c2", "severity": "change-requested", "file": "b.rs", "line": 9, "persona": "sec", "category": "auth", "summary": "Owner", "detail": "Unchecked.", "suggestion": "Check it."},
                {"id": "c1", "severity": "change-requested", "file": "a.rs", "line": 1, "persona": "sec", "category": "bug", "summary": "Race", "detail": "Lost.", "suggestion": ""},
            ],
            "tally": [{"name": "sec", "kept": {"changeRequested": 2, "nit": 0, "future": 0}, "status": "ok"}],
            "notes": ["Merged 1."],
        });
        let plan = json!({"skipped": [{"name": "perf", "reason": "no hot | path"}]});
        let decided = BTreeMap::from([("c1".to_owned(), true), ("n".to_owned(), false)]);
        let report = Report {
            aggregate: &aggregate,
            plan: &plan,
            decided: &decided,
        };

        assert_eq!(
            report.markdown(),
            "# mob-review report

| Severity | Findings | Fixed | Skipped | Open |
| --- | --- | --- | --- | --- |
| Change requested | 2 | 1 | 0 | 1 |
| Nit | 1 | 0 | 1 | 0 |
| Future | 0 | 0 | 0 | 0 |
| **Total** | 3 | 1 | 1 | 1 |

## Reviewers

| Reviewer | Change requested | Nit | Future | Status |
| --- | --- | --- | --- | --- |
| sec | 2 | 0 | 0 | ok |
| perf | — | — | — | skipped (no hot \\| path) |

- Merged 1.

## Change requested (2)

### `a.rs`

#### Line 1: Race

fixed · sec · bug

**Problem:**

Lost.

### `b.rs`

#### Line 9: Owner

open · sec · auth

**Problem:**

Unchecked.

**Suggestion:**

Check it.

## Nit (1)

### `b.rs`

#### Line 3: Name

skipped · style · naming

**Problem:**

Vague."
        );
    }
}
