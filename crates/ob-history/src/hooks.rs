//! `history --by hooks`: hook latency (p50/p95/max per hook and event, the slowest runs, calls with no recorded
//! `PreToolUse`), folded from `<meta>/hook-timing` and `<meta>/history`.
//!
//! Folded as a stream: a run keeps only its timings, and only the slowest few keep their stages.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::num::{js_number, round_js, to_fixed1};
use crate::store::{self, Line};

/// Slowest hook runs listed.
const OFFENDERS: usize = 10;

/// A run's per-stage times, in the order the file lists them (the dominant stage's tie-break depends on it).
#[derive(Debug, Default, Clone)]
pub struct Stages<'a>(pub Vec<(Cow<'a, str>, f64)>);

impl<'de: 'a, 'a> Deserialize<'de> for Stages<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<'a>(std::marker::PhantomData<&'a ()>);
        impl<'de: 'a, 'a> Visitor<'de> for V<'a> {
            type Value = Stages<'a>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of stage name to milliseconds")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Stages<'a>, A::Error> {
                let mut out = Vec::new();
                while let Some((k, v)) = map.next_entry::<Cow<'a, str>, f64>()? {
                    out.push((k, v));
                }
                Ok(Stages(out))
            }
        }
        d.deserialize_map(V(std::marker::PhantomData))
    }
}

/// The part of a run that took longest: `boot`, a named stage, or `other` for time no stage covers. The first of equals wins.
pub fn dominant_stage(ms: f64, boot: f64, stages: &[(Cow<'_, str>, f64)]) -> (String, f64) {
    let covered: f64 = stages.iter().map(|(_, v)| v).sum();
    let other = (ms - boot - covered).max(0.0);
    let parts = std::iter::once(("boot", boot))
        .chain(stages.iter().map(|(k, v)| (k.as_ref(), *v)))
        .chain(std::iter::once(("other", other)));
    let mut best = ("boot", boot);
    for p in parts {
        if p.1 > best.1 {
            best = p;
        }
    }
    (best.0.to_owned(), best.1)
}

/// The element at nearest rank `ceil(p/100 * n)` of `values`; 0 when empty.
pub fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "the rank is a small non-negative whole number"
    )]
    let rank = ((p / 100.0) * sorted.len() as f64).ceil().max(1.0) as usize - 1;
    sorted
        .get(rank.min(sorted.len() - 1))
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
    groups: HashMap<(String, String), Group>,
    /// Sorted slowest first, at most [`OFFENDERS`] long.
    slowest: Vec<Offender>,
}

impl RunAcc {
    /// Adds a `hook` record read from `ws`'s timing file; any other line is ignored.
    pub fn push(&mut self, ws: &str, l: &Line<'_>) {
        let (Some("hook"), Some(at), Some(hook), Some(ms), Some(boot)) =
            (l.kind.as_deref(), l.at, l.hook.as_deref(), l.ms, l.boot)
        else {
            return;
        };
        let event = l.event.as_deref().unwrap_or("");
        let stages: &[(Cow<'_, str>, f64)] = l.stages.as_ref().map_or(&[], |s| s.0.as_slice());

        let key = (hook.to_owned(), event.to_owned());
        let g = self.groups.entry(key).or_default();
        g.times.push(ms);
        g.boots.push(boot);
        match l.outcome.as_deref() {
            Some("block") => g.blocked += 1,
            Some("error") => g.errors += 1,
            _ => {}
        }
        if g.worst.as_ref().is_none_or(|(w, _)| ms > *w) {
            g.worst = Some((ms, dominant_stage(ms, boot, stages).0));
        }

        // slowest first, then newest; an equal run keeps the order it was read in
        let pos = self.slowest.partition_point(|o| match o.ms.total_cmp(&ms) {
            std::cmp::Ordering::Greater => true,
            std::cmp::Ordering::Equal => o.at >= at,
            std::cmp::Ordering::Less => false,
        });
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
                    tool: l
                        .tool
                        .as_deref()
                        .filter(|t| !t.is_empty())
                        .map(str::to_owned),
                },
            );
            self.slowest.truncate(OFFENDERS);
        }
    }

    /// Rows, slowest p95 first, and the slowest runs.
    pub fn finish(self) -> (Vec<Row>, Vec<Offender>) {
        let mut rows: Vec<Row> = self
            .groups
            .into_iter()
            .map(|((hook, event), g)| Row {
                hook,
                event,
                runs: g.times.len(),
                p50: percentile(&g.times, 50.0),
                p95: percentile(&g.times, 95.0),
                max: g.times.iter().copied().fold(f64::MIN, f64::max),
                boot_p95: percentile(&g.boots, 95.0),
                blocked: g.blocked,
                errors: g.errors,
                worst_stage: g.worst.map_or_default(|(_, s)| s),
            })
            .collect();
        rows.sort_by(|a, b| {
            b.p95
                .total_cmp(&a.p95)
                .then_with(|| a.hook.cmp(&b.hook))
                .then_with(|| a.event.cmp(&b.event))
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

/// Folds one workspace's history records into [`MissingPre`]; `since` ignores a call whose start the window cut off.
#[derive(Debug, Default)]
pub struct MissingAcc {
    started: HashSet<String>,
    ended: Vec<String>,
}

impl MissingAcc {
    pub fn push(&mut self, l: &Line<'_>, since: f64) {
        let (Some("claude"), Some(id), Some(at)) = (l.kind.as_deref(), l.id.as_deref(), l.at)
        else {
            return;
        };
        if id.is_empty() {
            return;
        }
        match l.event.as_deref() {
            Some("PreToolUse") => {
                self.started.insert(id.to_owned());
            }
            Some("PostToolUse" | "PostToolUseFailure") if at >= since => {
                self.ended.push(id.to_owned());
            }
            _ => {}
        }
    }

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
pub fn ms_text(n: f64) -> String {
    if n >= 1000.0 {
        format!("{}s", to_fixed1(n / 1000.0))
    } else {
        format!("{}ms", round_js(n))
    }
}

/// The text of `--by hooks`.
pub fn lines(rows: &[Row], offenders: &[Offender], missing: MissingPre) -> Vec<String> {
    if rows.is_empty() {
        return vec![
            "no hook runs recorded yet: they appear as the agent makes tool calls".to_owned(),
        ];
    }
    let mut out = vec![format!(
        "{:<11} {:<18} {:>6} {:>7} {:>7} {:>7} {:>9} {:>6} {:>6}  worst stage",
        "hook", "event", "runs", "p50", "p95", "max", "boot p95", "block", "error"
    )];
    for r in rows {
        out.push(format!(
            "{:<11} {:<18} {:>6} {:>7} {:>7} {:>7} {:>9} {:>6} {:>6}  {}",
            r.hook,
            or_q(&r.event),
            r.runs,
            ms_text(r.p50),
            ms_text(r.p95),
            ms_text(r.max),
            ms_text(r.boot_p95),
            r.blocked,
            r.errors,
            r.worst_stage
        ));
    }
    out.push(String::new());
    out.push("slowest runs:".to_owned());
    for o in offenders {
        let ws: String = o.ws.chars().take(24).collect();
        out.push(format!(
            "  {:>7}  {:<24} {:<10} {:<16} {:<10} {} {}",
            ms_text(o.ms),
            ws,
            o.hook,
            or_q(&o.event),
            o.tool.as_deref().unwrap_or(""),
            o.stage,
            ms_text(o.stage_ms)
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

fn or_q(s: &str) -> &str {
    if s.is_empty() { "?" } else { s }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Json<'a> {
    rows: &'a [Row],
    offenders: &'a [Offender],
    missing_pre: MissingPre,
}

/// What `overbridge history --by hooks` prints. `since` is epoch ms (0 for no window).
pub fn report(meta: &Path, ws: Option<&str>, since: f64, json: bool) -> anyhow::Result<String> {
    let history = meta.join("history");
    let timing = meta.join("hook-timing");
    let timing_names = ws.map_or_else(|| store::workspaces(&timing), |w| vec![w.to_owned()]);
    let history_names = ws.map_or_else(|| store::workspaces(&history), |w| vec![w.to_owned()]);

    let mut acc = RunAcc::default();
    for name in &timing_names {
        store::for_each(&timing, name, since, Some("\"hook\""), |l| {
            acc.push(name, l);
        });
    }
    let mut missing = MissingPre::default();
    for name in &history_names {
        let mut part = MissingAcc::default();
        store::for_each(&history, name, since, Some("\"claude\""), |l| {
            part.push(l, since);
        });
        let part = part.finish();
        missing.calls += part.calls;
        missing.missing += part.missing;
    }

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

    fn stages(s: &[(&'static str, f64)]) -> Vec<(Cow<'static, str>, f64)> {
        s.iter().map(|(k, v)| (Cow::Borrowed(*k), *v)).collect()
    }

    #[rstest]
    #[case(100.0, 60.0, &[("a", 10.0)], "boot", 60.0)]
    #[case(100.0, 10.0, &[("a", 30.0), ("b", 30.0)], "a", 30.0)]
    #[case(100.0, 10.0, &[("a", 20.0)], "other", 70.0)]
    fn dominant_stage_picks_the_longest_first_on_ties(
        #[case] ms: f64,
        #[case] boot: f64,
        #[case] s: &[(&'static str, f64)],
        #[case] stage: &str,
        #[case] want: f64,
    ) {
        assert_eq!(
            dominant_stage(ms, boot, &stages(s)),
            (stage.to_owned(), want)
        );
    }

    #[rstest]
    #[case(&[1.0, 2.0, 3.0, 4.0], 50.0, 2.0)]
    #[case(&[1.0, 2.0, 3.0, 4.0], 95.0, 4.0)]
    #[case(&[5.0], 95.0, 5.0)]
    #[case(&[], 95.0, 0.0)]
    fn percentile_is_nearest_rank(#[case] v: &[f64], #[case] p: f64, #[case] want: f64) {
        assert!(
            (percentile(v, p) - want).abs() < f64::EPSILON,
            "p{p} of {v:?}"
        );
    }

    #[rstest]
    #[case(850.4, "850ms")]
    #[case(1250.0, "1.3s")]
    #[case(0.4, "0ms")]
    fn ms_text_matches_the_typescript_wording(#[case] n: f64, #[case] want: &str) {
        assert_eq!(ms_text(n), want);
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
        for l in [
            line("PreToolUse", "a", 5.0),
            line("PostToolUse", "a", 6.0),
            line("PostToolUse", "b", 7.0),
            line("PostToolUseFailure", "c", 1.0),
        ] {
            acc.push(&l, 2.0);
        }
        let m = acc.finish();
        assert_eq!((m.calls, m.missing), (2, 1));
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
        let order: Vec<&str> = slowest.iter().map(|o| o.ws.as_str()).collect();
        assert_eq!(order, vec!["slow", "first", "second"]);
    }
}
