//! The numbers behind `findings stats`.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::cluster::{Cluster, clusters, parties, party};
use crate::collate::locale_cmp;
use crate::fields::{Object, shown, text};
use crate::reasons;
use crate::resolve::Resolved;

#[derive(Debug, Default)]
pub(crate) struct Row {
    pub(crate) key: String,
    pub(crate) findings: u64,
    pub(crate) actioned: u64,
    pub(crate) not_actioned: u64,
    pub(crate) pending: u64,
    /// Findings left for the user: decided, not fixed, never noise.
    pub(crate) left: u64,
    /// Findings the aggregate dropped as duplicates: overlap, outside the rates.
    pub(crate) duplicates: u64,
    /// In order of first appearance.
    pub(crate) by_reason: Vec<(String, u64)>,
    pub(crate) overlapping: u64,
    pub(crate) unique: u64,
    pub(crate) ignored: u64,
    pub(crate) noise: u64,
    pub(crate) decided: u64,
    pub(crate) unique_actioned: u64,
}

#[derive(Debug)]
pub(crate) struct Stats {
    pub(crate) total: usize,
    pub(crate) cross_source: usize,
    pub(crate) sources: Vec<Row>,
    pub(crate) reviewers: Vec<Row>,
    pub(crate) categories: Vec<Row>,
    pub(crate) matrix_sources: Vec<String>,
    pub(crate) cells: Vec<Vec<usize>>,
    pub(crate) sets: Vec<(String, usize)>,
    pub(crate) reasons: Vec<(String, usize)>,
}

const fn bump(count: &mut u64) {
    *count = count.saturating_add(1);
}

fn bump_reason(reasons: &mut Vec<(String, u64)>, reason: &str) {
    if let Some((_, count)) = reasons.iter_mut().find(|(name, _)| name == reason) {
        bump(count);
    } else {
        reasons.push((reason.to_owned(), 1));
    }
}

/// A finding the aggregate dropped because another reviewer had already raised it.
fn aggregate_duplicate(decision: &Object) -> bool {
    text(decision, "reason") == Some("duplicate") && text(decision, "by") == Some("aggregate")
}

/// `alone`: no other source or reviewer raised the issue.
fn tally(row: &mut Row, decision: Option<&Object>, alone: bool) {
    let duplicate = decision.is_some_and(aggregate_duplicate);
    let alone = alone && !duplicate;

    bump(&mut row.findings);
    bump(if alone {
        &mut row.unique
    } else {
        &mut row.overlapping
    });

    if duplicate {
        bump(&mut row.duplicates);

        return;
    }
    let outcome = decision.and_then(|found| text(found, "outcome"));
    let reason = decision.and_then(|found| text(found, "reason"));

    if outcome == Some("actioned") {
        bump(&mut row.actioned);
        bump(&mut row.decided);

        if alone {
            bump(&mut row.unique_actioned);
        }

        return;
    }

    if outcome != Some("not-actioned") {
        bump(&mut row.pending);

        return;
    }

    if reason == Some("needs-human") {
        bump(&mut row.left);
        bump(&mut row.decided);

        return;
    }
    bump(&mut row.not_actioned);
    bump(&mut row.decided);
    let Some(reason) = reason.filter(|name| !name.is_empty()) else {
        return;
    };

    bump_reason(&mut row.by_reason, reason);

    if reasons::is_noise(reason) {
        bump(&mut row.noise);
    }

    if reason == "ignored" {
        bump(&mut row.ignored);
    }
}

fn rows_by(
    groups: &[Cluster],
    findings: &[Resolved],
    key_of: fn(&Object) -> String,
    others_of: fn(&Cluster) -> usize,
) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut slots: BTreeMap<String, usize> = BTreeMap::new();

    for group in groups {
        for found in group
            .members
            .iter()
            .filter_map(|member| findings.get(*member))
        {
            let key = key_of(&found.record);
            let slot = *slots.entry(key.clone()).or_insert_with(|| {
                rows.push(Row {
                    key,
                    ..Row::default()
                });

                rows.len().saturating_sub(1)
            });

            if let Some(row) = rows.get_mut(slot) {
                tally(row, found.disposition.as_ref(), others_of(group) < 2);
            }
        }
    }
    rows.sort_by(|left, right| {
        right
            .findings
            .cmp(&left.findings)
            .then_with(|| locale_cmp(&left.key, &right.key))
    });

    rows
}

fn reviewer_key(record: &Object) -> String {
    match text(record, "source") {
        Some("coderabbit-cli") => shown(record, "reviewer"),
        _ => party(record),
    }
}

fn category_key(record: &Object) -> String {
    let category = text(record, "category")
        .filter(|name| !name.is_empty())
        .unwrap_or("-");

    format!("{}/{category}", party(record))
}

/// Zero unless `from` and `with` both raised the issue.
fn shared(groups: &[Cluster], findings: &[Resolved], from: &str, with: &str) -> usize {
    groups
        .iter()
        .filter(|group| {
            let raised = |name: &str| group.sources.iter().any(|source| source == name);

            raised(from) && (from == with || raised(with))
        })
        .map(|group| {
            group
                .members
                .iter()
                .filter_map(|member| findings.get(*member))
                .filter(|found| party(&found.record) == from)
                .count()
        })
        .fold(0, usize::saturating_add)
}

fn issue_sets(groups: &[Cluster]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();

    for group in groups {
        let count = counts.entry(group.sources.join("+")).or_default();

        *count = count.saturating_add(1);
    }
    let mut sets: Vec<(String, usize)> = counts.into_iter().collect();

    sets.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then_with(|| locale_cmp(&left.0, &right.0))
    });

    sets
}

fn reason_counts(findings: &[Resolved]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();

    for reason in findings
        .iter()
        .filter_map(|found| found.disposition.as_ref())
        .filter(|decision| !aggregate_duplicate(decision))
        .filter_map(|decision| text(decision, "reason"))
        .filter(|name| !name.is_empty())
    {
        if let Some((_, count)) = counts.iter_mut().find(|(name, _)| name == reason) {
            *count = count.saturating_add(1);
        } else {
            counts.push((reason.to_owned(), 1));
        }
    }
    counts.sort_by_key(|entry| std::cmp::Reverse(entry.1));

    counts
}

pub(crate) fn stats(findings: &[Resolved], links: &[Object]) -> Stats {
    let groups = clusters(findings, links);
    let present = parties(findings.iter());
    let cells = present
        .iter()
        .map(|from| {
            present
                .iter()
                .map(|with| shared(&groups, findings, from, with))
                .collect()
        })
        .collect();

    Stats {
        total: findings.len(),
        cross_source: groups
            .iter()
            .filter(|group| group.sources.len() > 1)
            .map(|group| group.members.len())
            .fold(0, usize::saturating_add),
        sources: rows_by(&groups, findings, party, |group| group.sources.len()),
        reviewers: rows_by(&groups, findings, reviewer_key, |group| {
            group.reviewers.len()
        }),
        categories: rows_by(&groups, findings, category_key, |group| group.sources.len()),
        matrix_sources: present,
        cells,
        sets: issue_sets(&groups),
        reasons: reason_counts(findings),
    }
}

impl Row {
    fn to_value(&self) -> Value {
        let by_reason: Map<String, Value> = self
            .by_reason
            .iter()
            .map(|(name, count)| (name.clone(), Value::from(*count)))
            .collect();

        json!({
            "key": self.key,
            "findings": self.findings,
            "actioned": self.actioned,
            "notActioned": self.not_actioned,
            "pending": self.pending,
            "left": self.left,
            "duplicates": self.duplicates,
            "byReason": by_reason,
            "overlapping": self.overlapping,
            "unique": self.unique,
            "ignored": self.ignored,
            "noise": self.noise,
            "decided": self.decided,
            "uniqueActioned": self.unique_actioned,
        })
    }
}

impl Stats {
    /// Keys in a fixed order.
    pub(crate) fn to_value(&self) -> Value {
        let rows = |list: &[Row]| Value::Array(list.iter().map(Row::to_value).collect());

        json!({
            "total": self.total,
            "crossSource": self.cross_source,
            "sources": rows(&self.sources),
            "reviewers": rows(&self.reviewers),
            "categories": rows(&self.categories),
            "matrix": {"sources": self.matrix_sources, "cells": self.cells},
            "sets": self.sets.iter().map(|(key, issues)| json!({"key": key, "issues": issues})).collect::<Vec<_>>(),
            "reasons": self.reasons.iter().map(|(reason, count)| json!({"reason": reason, "n": count})).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn found(id: &str, source: &str, reviewer: &str, file: &str) -> Resolved {
        let record = json!({"id": id, "ws": "w", "source": source, "reviewer": reviewer, "file": file, "line": 1, "summary": "Unvalidated shell input", "recommendation": ""});

        Resolved {
            record: record.as_object().cloned().unwrap_or_default(),
            disposition: None,
        }
    }

    fn keys(rows: &[Row]) -> Vec<(&str, u64)> {
        rows.iter()
            .map(|row| (row.key.as_str(), row.overlapping))
            .collect()
    }

    #[test]
    fn findings_left_for_the_user_and_aggregate_duplicates_are_neither_noise_nor_open() {
        let decided = |reason: &str, by: &str| {
            let decision = json!({"outcome": "not-actioned", "reason": reason, "by": by});

            Resolved {
                disposition: decision.as_object().cloned(),
                ..found(reason, "panel", "security", "a.ts")
            }
        };
        let got = stats(
            &[
                decided("needs-human", "agent"),
                decided("duplicate", "aggregate"),
                decided("duplicate", "agent"),
            ],
            &[],
        );
        let rows = got.sources.iter().map(|row| {
            (
                row.left,
                row.duplicates,
                row.pending,
                row.decided,
                row.noise,
                row.unique,
            )
        });

        assert_eq!(rows.collect::<Vec<_>>(), vec![(1, 1, 0, 2, 1, 2)]);
        assert_eq!(
            got.reasons,
            vec![("needs-human".to_owned(), 1), ("duplicate".to_owned(), 1)]
        );
    }

    #[test]
    fn personas_and_other_bots_each_have_a_row_and_overlap_each_other() {
        let findings = [
            found("a", "panel", "security", "a.ts"),
            found("b", "panel", "testing", "a.ts"),
            found("c", "other-bot", "dependabot[bot]", "b.ts"),
            found("d", "other-bot", "sonarcloud[bot]", "b.ts"),
            found("e", "other-bot", "other-bot", "c.ts"),
        ];
        let got = stats(&findings, &[]);

        assert_eq!(
            keys(&got.sources),
            vec![
                ("dependabot[bot]", 1),
                ("security", 1),
                ("sonarcloud[bot]", 1),
                ("testing", 1),
                ("unnamed bot", 0),
            ]
        );
        assert_eq!(
            got.matrix_sources,
            vec![
                "security",
                "testing",
                "dependabot[bot]",
                "sonarcloud[bot]",
                "unnamed bot"
            ]
        );
        assert_eq!(
            got.cells.first(),
            Some(&vec![1, 1, 0, 0, 0]),
            "security overlaps testing only"
        );
        assert_eq!(
            got.categories.iter().map(|row| row.key.as_str()).next(),
            Some("dependabot[bot]/-")
        );
    }
}
