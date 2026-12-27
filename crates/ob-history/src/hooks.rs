//! `history --by hooks`: hook latency (p50/p95/max per hook and event, the slowest runs, calls with no recorded
//! `PreToolUse`), folded from `<meta>/hook-timing` and `<meta>/history`.
//!
//! Folded as a stream: a run keeps only its timings, and only the slowest few keep their stages.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fmt;

use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::HistoryError;
use crate::num::{js_number, rank_of, round_js, to_fixed1};
use crate::perf;
use crate::store::{self, Line};

/// Slowest hook runs listed.
const OFFENDERS: usize = 10;

/// The stage a hook spends waiting on purpose (the agent gate's queue). It is not latency, so no time counts it.
const WAIT_STAGE: &str = "wait";

/// A run's per-stage times, in the order the file lists them (the dominant stage's tie-break depends on it).
#[derive(Debug, Default, Clone)]
pub struct Stages<'a>(pub Vec<(Cow<'a, str>, f64)>);

struct Val<'a>(std::marker::PhantomData<&'a ()>);

impl<'de: 'a, 'a> Visitor<'de> for Val<'a> {
    type Value = Stages<'a>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a map of stage name to milliseconds")
    }

    fn visit_map<First: MapAccess<'de>>(self, mut map: First) -> Result<Stages<'a>, First::Error> {
        let mut out = Vec::new();
        while let Some((label, value)) = map.next_entry::<Cow<'a, str>, f64>()? {
            out.push((label, value));
        }
        Ok(Stages(out))
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for Stages<'a> {
    fn deserialize<De: Deserializer<'de>>(data: De) -> Result<Self, De::Error> {
        data.deserialize_map(Val(std::marker::PhantomData))
    }
}

/// The part of a run that took longest: `boot`, a named stage, or `other` for time no stage covers. The first of equals wins.
#[must_use]
pub fn dominant_stage(ms: f64, boot: f64, stages: &[(Cow<'_, str>, f64)]) -> (String, f64) {
    let covered: f64 = stages.iter().map(|(_, value)| value).sum();
    let other = (ms - boot - covered).max(0.0);
    let parts = std::iter::once(("boot", boot))
        .chain(stages.iter().map(|(label, value)| (label.as_ref(), *value)))
        .chain(std::iter::once(("other", other)));
    let mut best = ("boot", boot);
    for point in parts {
        if point.1 > best.1 {
            best = point;
        }
    }
    (best.0.to_owned(), best.1)
}

/// The element at nearest rank `ceil(p/100 * n)` of `values`; 0 when empty.
pub fn percentile(values: &[f64], point: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = rank_of(point / 100.0, sorted.len());
    sorted
        .get(rank.min(crate::num::last_index(&sorted)))
        .copied()
        .unwrap_or(0.0)
}

/// One row per hook and event.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub hook: String,
    pub event: String,
    pub runs: usize,
    #[serde(serialize_with = "js_number")]
    pub p50: f64,
    #[serde(serialize_with = "js_number")]
    pub p95: f64,
    #[serde(serialize_with = "js_number")]
    pub max: f64,
    #[serde(serialize_with = "js_number")]
    pub boot_p95: f64,
    pub blocked: usize,
    pub errors: usize,
    pub worst_stage: String,
}

/// One run among the slowest.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offender {
    pub ws: String,
    #[serde(serialize_with = "js_number")]
    pub at: f64,
    pub hook: String,
    pub event: String,
    #[serde(serialize_with = "js_number")]
    pub ms: f64,
    pub stage: String,
    #[serde(serialize_with = "js_number")]
    pub stage_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
}

#[derive(Debug, Default)]
struct Group {
    times: Vec<f64>,
    boots: Vec<f64>,
    blocked: usize,
    errors: usize,
    /// The slowest run so far (the first of equals): its `ms` and dominant stage.
    worst: Option<(f64, String)>,
}

/// Hook runs folded as they are read.
#[derive(Debug, Default)]
pub struct RunAcc {
    groups: BTreeMap<(String, String), Group>,
    /// Sorted slowest first, at most [`OFFENDERS`] long.
    slowest: Vec<Offender>,
}

impl RunAcc {
    /// Adds a `hook` record read from `ws`'s timing file; any other line is ignored.
    pub fn push(&mut self, ws: &str, last: &Line<'_>) {
        let (Some("hook"), Some(at), Some(hook), Some(ms), Some(boot)) = (
            last.kind.as_deref(),
            last.at,
            last.hook.as_deref(),
            last.ms,
            last.boot,
        ) else {
            return;
        };
        let event = last.event.as_deref().unwrap_or("");
        let mut stages = last.stages.as_ref().map_or_default(|text| text.0.clone());
        let waited: f64 = stages
            .extract_if(.., |(label, _)| label == WAIT_STAGE)
            .map(|(_, value)| value)
            .sum();
        // stored times have one decimal; keep the difference at one
        let ms = round_js((ms - waited).max(0.0) * 10.0) / 10.0;
        let stages = stages.as_slice();

        let key = (hook.to_owned(), event.to_owned());
        let group = self.groups.entry(key).or_default();
        group.times.push(ms);
        group.boots.push(boot);
        match last.outcome.as_deref() {
            Some("block") => group.blocked = group.blocked.saturating_add(1),
            Some("error") => group.errors = group.errors.saturating_add(1),
            _ => {}
        }
        if group.worst.as_ref().is_none_or(|(weight, _)| ms > *weight) {
            group.worst = Some((ms, dominant_stage(ms, boot, stages).0));
        }

        let pos = self.place(ms, at);
        if pos < OFFENDERS {
            let (stage, stage_ms) = dominant_stage(ms, boot, stages);
            self.slowest.insert(
                pos,
                Offender {
                    ws: ws.to_owned(),
                    at,
                    hook: hook.to_owned(),
                    event: event.to_owned(),
                    ms,
                    stage,
                    stage_ms: round_js(stage_ms * 10.0) / 10.0,
                    tool: last
                        .tool
                        .as_deref()
                        .filter(|item| !item.is_empty())
                        .map(str::to_owned),
                },
            );
            self.slowest.truncate(OFFENDERS);
        }
    }

    /// The fold of `self`'s lines followed by those of `later`.
    fn followed_by(mut self, later: Self) -> Self {
        for (key, next) in later.groups {
            let group = self.groups.entry(key).or_default();
            group.times.extend(next.times);
            group.boots.extend(next.boots);
            group.blocked = group.blocked.saturating_add(next.blocked);
            group.errors = group.errors.saturating_add(next.errors);
            if let Some(worst) = next.worst
                && group.worst.as_ref().is_none_or(|(ms, _)| worst.0 > *ms)
            {
                group.worst = Some(worst);
            }
        }
        for run in later.slowest {
            let pos = self.place(run.ms, run.at);
            self.slowest.insert(pos, run);
            self.slowest.truncate(OFFENDERS);
        }

        self
    }

    /// Where a run goes in `slowest`: slowest first, then newest; an equal run keeps the order it was read in.
    fn place(&self, ms: f64, at: f64) -> usize {
        self.slowest
            .partition_point(|held| match held.ms.total_cmp(&ms) {
                std::cmp::Ordering::Greater => true,
                std::cmp::Ordering::Equal => held.at >= at,
                std::cmp::Ordering::Less => false,
            })
    }

    /// Rows, slowest p95 first, and the slowest runs.
    #[must_use]
    pub fn finish(self) -> (Vec<Row>, Vec<Offender>) {
        let mut rows: Vec<Row> = self
            .groups
            .into_iter()
            .map(|((hook, event), group)| Row {
                hook,
                event,
                runs: group.times.len(),
                p50: percentile(&group.times, 50.0),
                p95: percentile(&group.times, 95.0),
                max: group.times.iter().copied().fold(f64::MIN, f64::max),
                boot_p95: percentile(&group.boots, 95.0),
                blocked: group.blocked,
                errors: group.errors,
                worst_stage: group.worst.map_or_default(|(_, text)| text),
            })
            .collect();
        rows.sort_by(|first, second| {
            second
                .p95
                .total_cmp(&first.p95)
                .then_with(|| first.hook.cmp(&second.hook))
                .then_with(|| first.event.cmp(&second.event))
        });
        (rows, self.slowest)
    }
}

/// Tool calls that finished, and the ones with no recorded `PreToolUse`.
#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct MissingPre {
    pub calls: usize,
    pub missing: usize,
}

impl MissingPre {
    const fn plus(self, other: Self) -> Self {
        Self {
            calls: self.calls.saturating_add(other.calls),
            missing: self.missing.saturating_add(other.missing),
        }
    }
}

/// Folds one workspace's history records into [`MissingPre`]; `since` ignores a call whose start the window cut off.
#[derive(Debug, Default)]
pub struct MissingAcc {
    started: HashSet<String>,
    ended: Vec<String>,
}

impl MissingAcc {
    pub fn push(&mut self, last: &Line<'_>, since: f64) {
        let (Some("claude"), Some(id), Some(at)) =
            (last.kind.as_deref(), last.id.as_deref(), last.at)
        else {
            return;
        };
        if id.is_empty() {
            return;
        }
        match last.event.as_deref() {
            Some("PreToolUse") => {
                self.started.insert(id.to_owned());
            }
            Some("PostToolUse" | "PostToolUseFailure") if at >= since => {
                self.ended.push(id.to_owned());
            }
            _ => {}
        }
    }

    #[must_use]
    pub fn finish(self) -> MissingPre {
        MissingPre {
            calls: self.ended.len(),
            missing: self
                .ended
                .iter()
                .filter(|id| !self.started.contains(*id))
                .count(),
        }
    }
}

/// `850ms`, `1.3s`.
#[must_use]
pub fn ms_text(total: f64) -> String {
    if total >= 1000.0 {
        format!("{}s", to_fixed1(total / 1000.0))
    } else {
        format!("{}ms", round_js(total))
    }
}

/// The text of `--by hooks`.
#[must_use]
pub fn lines(rows: &[Row], offenders: &[Offender], missing: MissingPre) -> Vec<String> {
    if rows.is_empty() {
        return vec![
            "no hook runs recorded yet. They appear as the agent makes tool calls".to_owned(),
        ];
    }
    let mut out = vec![format!(
        "{:<11} {:<18} {:>6} {:>7} {:>7} {:>7} {:>9} {:>6} {:>6}  worst stage",
        "hook", "event", "runs", "p50", "p95", "max", "boot p95", "block", "error"
    )];
    for row in rows {
        out.push(format!(
            "{:<11} {:<18} {:>6} {:>7} {:>7} {:>7} {:>9} {:>6} {:>6}  {}",
            row.hook,
            or_q(&row.event),
            row.runs,
            ms_text(row.p50),
            ms_text(row.p95),
            ms_text(row.max),
            ms_text(row.boot_p95),
            row.blocked,
            row.errors,
            row.worst_stage
        ));
    }
    out.push(String::new());
    out.push("slowest runs:".to_owned());
    for opts in offenders {
        let ws: String = opts.ws.chars().take(24).collect();
        out.push(format!(
            "  {:>7}  {:<24} {:<10} {:<16} {:<10} {} {}",
            ms_text(opts.ms),
            ws,
            opts.hook,
            or_q(&opts.event),
            opts.tool.as_deref().unwrap_or(""),
            opts.stage,
            ms_text(opts.stage_ms)
        ));
    }
    out.push(String::new());
    let note = if missing.missing > 0 {
        " (a hook killed at its timeout, or one that never started)"
    } else {
        ""
    };
    out.push(format!(
        "tool calls with no recorded PreToolUse: {} of {}{note}",
        missing.missing, missing.calls
    ));
    out
}

const fn or_q(text: &str) -> &str {
    if text.is_empty() { "?" } else { text }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Json<'a> {
    rows: &'a [Row],
    offenders: &'a [Offender],
    missing_pre: MissingPre,
}

fn missing_in(logs: &dyn store::Logs, ws: &str, since: f64) -> MissingPre {
    let mut part = MissingAcc::default();
    store::for_each_in(logs, ("history", ws), since, Some("\"claude\""), |line| {
        part.push(line, since);
    });
    part.finish()
}

/// What `overbridge history --by hooks` prints. `since` is epoch ms (0 for no window).
///
/// # Errors
///
/// Returns an error when the JSON report cannot be serialised.
pub fn report(
    logs: &dyn store::Logs,
    ws: Option<&str>,
    since: f64,
    json: bool,
) -> Result<String, HistoryError> {
    let timing_names = ws.map_or_else(
        || logs.workspaces("hook-timing"),
        |weight| vec![weight.to_owned()],
    );
    let history_names = ws.map_or_else(
        || logs.workspaces("history"),
        |weight| vec![weight.to_owned()],
    );

    let acc = perf::in_parts(&timing_names, |names| {
        let mut acc = RunAcc::default();
        for name in names {
            store::for_each_in(
                logs,
                ("hook-timing", name),
                since,
                Some("\"hook\""),
                |line| acc.push(name, line),
            );
        }
        acc
    })?
    .into_iter()
    .fold(RunAcc::default(), RunAcc::followed_by);
    let missing = perf::in_parts(&history_names, |names| {
        names
            .iter()
            .map(|name| missing_in(logs, name, since))
            .fold(MissingPre::default(), MissingPre::plus)
    })?
    .into_iter()
    .fold(MissingPre::default(), MissingPre::plus);

    let (rows, offenders) = acc.finish();
    if json {
        return Ok(serde_json::to_string_pretty(&Json {
            rows: &rows,
            offenders: &offenders,
            missing_pre: missing,
        })?);
    }
    Ok(lines(&rows, &offenders, missing).join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn stages(text: &[(&'static str, f64)]) -> Vec<(Cow<'static, str>, f64)> {
        text.iter()
            .map(|(label, value)| (Cow::Borrowed(*label), *value))
            .collect()
    }

    #[rstest]
    #[case(100.0, 60.0, &[("a", 10.0)], "boot", 60.0)]
    #[case(100.0, 10.0, &[("a", 30.0), ("b", 30.0)], "a", 30.0)]
    #[case(100.0, 10.0, &[("a", 20.0)], "other", 70.0)]
    fn dominant_stage_picks_the_longest_first_on_ties(
        #[case] ms: f64,
        #[case] boot: f64,
        #[case] text: &[(&'static str, f64)],
        #[case] stage: &str,
        #[case] want: f64,
    ) {
        assert_eq!(
            dominant_stage(ms, boot, &stages(text)),
            (stage.to_owned(), want)
        );
    }

    #[rstest]
    #[case(&[1.0, 2.0, 3.0, 4.0], 50.0, 2.0)]
    #[case(&[1.0, 2.0, 3.0, 4.0], 95.0, 4.0)]
    #[case(&[5.0], 95.0, 5.0)]
    #[case(&[], 95.0, 0.0)]
    fn percentile_is_nearest_rank(#[case] value: &[f64], #[case] point: f64, #[case] want: f64) {
        assert!(
            (percentile(value, point) - want).abs() < f64::EPSILON,
            "p{point} of {value:?}"
        );
    }

    #[rstest]
    #[case(850.4, "850ms")]
    #[case(1250.0, "1.3s")]
    #[case(0.4, "0ms")]
    fn ms_text_matches_the_typescript_wording(#[case] total: f64, #[case] want: &str) {
        assert_eq!(ms_text(total), want);
    }

    #[test]
    fn missing_pre_counts_ends_without_a_start() {
        let line = |event: &'static str, id: &'static str, at: f64| Line {
            kind: Some("claude".into()),
            at: Some(at),
            event: Some(event.into()),
            id: Some(id.into()),
            ..Line::default()
        };
        let mut acc = MissingAcc::default();
        for last in [
            line("PreToolUse", "a", 5.0),
            line("PostToolUse", "a", 6.0),
            line("PostToolUse", "b", 7.0),
            line("PostToolUseFailure", "c", 1.0),
        ] {
            acc.push(&last, 2.0);
        }
        let model = acc.finish();
        assert_eq!((model.calls, model.missing), (2, 1));
    }

    #[test]
    fn a_deliberate_wait_is_left_out_of_every_time() {
        let mut acc = RunAcc::default();
        acc.push(
            "w",
            &Line {
                kind: Some("hook".into()),
                at: Some(1.0),
                hook: Some("agent-gate".into()),
                ms: Some(5100.3),
                boot: Some(60.0),
                stages: Some(Stages(stages(&[("config", 30.0), ("wait", 5000.1)]))),
                ..Line::default()
            },
        );
        let (rows, slowest) = acc.finish();
        let row = rows.first().expect("one row");
        let run = slowest.first().expect("one run");

        assert_eq!(
            (row.p95, row.max, row.worst_stage.as_str()),
            (100.2, 100.2, "boot")
        );
        assert_eq!((run.ms, run.stage.as_str()), (100.2, "boot"));
    }

    #[test]
    fn folds_of_two_parts_join_as_one_fold() {
        let run = |ws: &'static str, ms: f64, stage: &'static str| Line {
            kind: Some("hook".into()),
            at: Some(1.0),
            hook: Some("guard".into()),
            event: Some("PreToolUse".into()),
            tool: Some(ws.into()),
            ms: Some(ms),
            boot: Some(1.0),
            outcome: Some("block".into()),
            stages: Some(Stages(stages(&[(stage, ms - 1.0)]))),
            ..Line::default()
        };
        let part = |runs: &[(&'static str, f64, &'static str)]| {
            let mut acc = RunAcc::default();
            for (ws, ms, stage) in runs {
                acc.push(ws, &run(ws, *ms, stage));
            }
            acc
        };

        let (rows, slowest) = part(&[("a", 9.0, "first")])
            .followed_by(part(&[("b", 9.0, "second"), ("c", 20.0, "third")]))
            .followed_by(part(&[("d", 20.0, "fourth")]))
            .finish();
        let row = rows.first().expect("one row");
        let order: Vec<&str> = slowest.iter().map(|run| run.ws.as_str()).collect();

        assert_eq!(
            (row.runs, row.blocked, row.max, row.worst_stage.as_str()),
            (4, 4, 20.0, "third")
        );
        assert_eq!(order, vec!["c", "d", "a", "b"]);
    }

    #[test]
    fn slowest_runs_keep_read_order_on_equal_time_and_stamp() {
        let run = |ws: &'static str, ms: f64| Line {
            kind: Some("hook".into()),
            at: Some(1.0),
            hook: Some("guard".into()),
            ms: Some(ms),
            boot: Some(1.0),
            event: Some(ws.into()),
            ..Line::default()
        };
        let mut acc = RunAcc::default();
        for (ws, ms) in [("first", 5.0), ("second", 5.0), ("slow", 9.0)] {
            acc.push(ws, &run(ws, ms));
        }
        let (_, slowest) = acc.finish();
        let order: Vec<&str> = slowest.iter().map(|opts| opts.ws.as_str()).collect();
        assert_eq!(order, vec!["slow", "first", "second"]);
    }
}
