//! The numbers behind `findings stats`: `findingsStats` of `src/findings.ts`.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::cluster::{Cluster, SOURCES, clusters};
use crate::collate::locale_cmp;
use crate::fields::{Object, shown, text};
use crate::reasons;
use crate::resolve::Resolved;

/// The counts of one reviewer, source or category.
#[derive(Debug, Default)]
pub(crate) struct Row {
    pub(crate) key: String,
    pub(crate) findings: u64,
    pub(crate) actioned: u64,
    pub(crate) not_actioned: u64,
    pub(crate) pending: u64,
    /// Reasons in the order each first appeared.
    pub(crate) by_reason: Vec<(String, u64)>,
    pub(crate) overlapping: u64,
    pub(crate) unique: u64,
    pub(crate) ignored: u64,
    pub(crate) noise: u64,
    pub(crate) decided: u64,
    pub(crate) unique_actioned: u64,
}

/// Every grouping of the findings with the overlap between sources and between reviewers.
#[derive(Debug)]
pub(crate) struct Stats {
    pub(crate) total: usize,
    pub(crate) cross_source: usize,
    pub(crate) sources: Vec<Row>,
    pub(crate) reviewers: Vec<Row>,
    pub(crate) categories: Vec<Row>,
    pub(crate) matrix_sources: Vec<&'static str>,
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

/// Counts one finding into its row; `alone` is that no other source or reviewer raised the same issue.
fn tally(row: &mut Row, decision: Option<&Object>, alone: bool) {
    bump(&mut row.findings);
    bump(if alone {
        &mut row.unique
    } else {
        &mut row.overlapping
    });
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

    if outcome != Some("not-actioned") || reason == Some("needs-human") {
        bump(&mut row.pending);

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

fn source_key(record: &Object) -> String {
    shown(record, "source")
}

fn reviewer_key(record: &Object) -> String {
    match text(record, "source") {
        Some("panel" | "coderabbit-cli") => shown(record, "reviewer"),
        _ => shown(record, "source"),
    }
}

fn category_key(record: &Object) -> String {
    let category = text(record, "category")
        .filter(|name| !name.is_empty())
        .unwrap_or("-");

    format!("{}/{category}", shown(record, "source"))
}

/// How many findings of source `from` an issue holds, when `from` and `with` both raised it.
fn shared(groups: &[Cluster], findings: &[Resolved], from: &str, with: &str) -> usize {
    groups
        .iter()
        .filter(|group| {
            group.sources.contains(&from) && (from == with || group.sources.contains(&with))
        })
        .map(|group| {
            group
                .members
                .iter()
                .filter_map(|member| findings.get(*member))
                .filter(|found| text(&found.record, "source") == Some(from))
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

/// The stats of `findings` and the agent's `links` between them.
pub(crate) fn stats(findings: &[Resolved], links: &[Object]) -> Stats {
    let groups = clusters(findings, links);
    let present: Vec<&'static str> = SOURCES
        .into_iter()
        .filter(|source| {
            findings
                .iter()
                .any(|found| text(&found.record, "source") == Some(source))
        })
        .collect();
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
        sources: rows_by(&groups, findings, source_key, |group| group.sources.len()),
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
    /// The object `JSON.stringify` printed, keys in the order the TypeScript built them.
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
