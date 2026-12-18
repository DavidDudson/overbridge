//! `findings ls` and `findings stats`: the readers of the findings store (`listOrStats` of `src/findings-cmd.ts`).

use crate::args::Words;
use crate::cluster::SOURCES;
use crate::failure::Failure;
use crate::fields::{Object, at, text};
use crate::js;
use crate::number::to_number;
use crate::render::{render_finding, render_stats};
use crate::resolve::{Folded, resolve};
use crate::stats::stats;
use crate::store::Store;
use serde_json::Value;

const DEFAULT_DAYS: f64 = 30.0;

const DAY_MS: f64 = 86_400_000.0;

fn days_of(words: &Words) -> Result<f64, Failure> {
    let days = words.days.as_deref().map_or(DEFAULT_DAYS, to_number);

    if js::is_whole(days) && days > 0.0 {
        Ok(days)
    } else {
        Err(Failure(format!(
            "--days {}: expected a whole number of days above 0",
            words.days.as_deref().unwrap_or_default()
        )))
    }
}

fn check_source(words: &Words) -> Result<(), Failure> {
    match words.source.as_deref() {
        Some(source) if !SOURCES.contains(&source) => Err(Failure(format!(
            "--source {source}: expected {}",
            SOURCES.join(", ")
        ))),
        _ => Ok(()),
    }
}

/// The resolved findings and links in the window, filtered by repo and source.
fn read(words: &Words, store: &Store, now_ms: f64, days: f64) -> Folded {
    let records = words
        .ws
        .as_deref()
        .filter(|name| !name.is_empty())
        .map_or_else(|| store.read_all(), |name| store.read(name));
    let mut folded = resolve(records, days.mul_add(-DAY_MS, now_ms));
    let repo = words.repo.as_deref().filter(|name| !name.is_empty());
    let source = words.source.as_deref().filter(|name| !name.is_empty());

    folded.findings.retain(|found| {
        repo.is_none_or(|wanted| text(&found.record, "repo") == Some(wanted))
            && source.is_none_or(|wanted| text(&found.record, "source") == Some(wanted))
    });

    folded
}

fn as_json(found: &crate::resolve::Resolved) -> Value {
    let mut record: Object = found.record.clone();

    if let Some(decision) = &found.disposition {
        record.insert("disposition".to_owned(), Value::Object(decision.clone()));
    }

    Value::Object(record)
}

fn listing(words: &Words, folded: Folded) -> String {
    let mut shown: Vec<_> = folded
        .findings
        .into_iter()
        .filter(|found| {
            !words.open
                || found
                    .disposition
                    .as_ref()
                    .is_none_or(|decision| text(decision, "reason") == Some("needs-human"))
        })
        .collect();

    shown.sort_by(|left, right| at(&right.record).total_cmp(&at(&left.record)));

    if words.json {
        return js::stringify(Some(&Value::Array(shown.iter().map(as_json).collect())));
    }

    if shown.is_empty() {
        return "no findings".to_owned();
    }

    shown
        .iter()
        .map(|found| render_finding(found, words.full))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `sub` is `ls` or `stats`; the text to print.
pub(crate) fn run(sub: &str, words: &Words, store: &Store, now_ms: u64) -> Result<String, Failure> {
    let days = days_of(words)?;

    check_source(words)?;
    let now = serde_json::Number::from(now_ms)
        .as_f64()
        .unwrap_or_default();
    let folded = read(words, store, now, days);

    if sub == "ls" {
        return Ok(listing(words, folded));
    }
    let numbers = stats(&folded.findings, &folded.links);

    Ok(if words.json {
        js::stringify(Some(&numbers.to_value()))
    } else {
        render_stats(&numbers, days)
    })
}
