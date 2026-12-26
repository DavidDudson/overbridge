//! `history --by lsp`: how the language-server nudges did, and where each rule stands on the road from nudge to refuse-once to deny.
//!
//! Folded from the rule events the hook logs (`<meta>/lsp-rules/<ws>.jsonl`: a rule id, an event and a language, never command or
//! prompt text) and from the `claude` call records for the weekly comparison. The server side (state time, cold start, query
//! latency, evictions, restarts, rss) has no source; `servers` stays empty and the promotion fold treats every
//! server-side input it lacks as unmet, so a rule is never promoted on data that does not exist.
//!
//! The fold (`fold`) is pure: it reads a rule's counters and the step it runs at and says whether it meets the entry conditions of
//! the language-server rules or must drop a step. `report` writes its answer to `<meta>/lsp-promotion.json`, which the
//! hook reads without folding anything on its fast path.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::HistoryError;
use crate::num::to_i64;
use crate::store;

/// The rolling window the fold judges a rule over.
const WINDOW_MS: f64 = 7.0 * 24.0 * 3_600_000.0;

/// A read this long (characters) is a whole-file read for the weekly comparison.
const LONG_READ_CHARS: f64 = 12_000.0;

/// The marker the hook reads: the newest fold per rule.
pub const MARKER: &str = "lsp-promotion.json";

/// The steps a rule runs at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    Nudge,
    RefuseOnce,
    Deny,
}

impl Step {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "nudge" => Some(Self::Nudge),
            "refuse-once" => Some(Self::RefuseOnce),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }

    const fn below(self) -> Self {
        match self {
            Self::Nudge | Self::RefuseOnce => Self::Nudge,
            Self::Deny => Self::RefuseOnce,
        }
    }
}

/// The numbers of the fold's entry and demotion rules.
#[derive(Debug, Clone, Copy)]
pub struct Thresholds {
    /// Fires needed in the window before a promotion is judged.
    pub min_fires: u64,
    /// Fires needed before a demotion is judged, so a handful of calls cannot drop a rule.
    pub min_demote_fires: u64,
    /// Nudge to refuse-once needs follow-up adoption under this share.
    pub adoption_below: f64,
    /// Nudge to refuse-once needs a false-positive rate under this share.
    pub false_positive_below: f64,
    /// Nudge to refuse-once needs a median tool latency under this many milliseconds.
    pub median_latency_ms: f64,
    /// Nudge to refuse-once needs the server ready on more than this share of fires.
    pub ready_above: f64,
    /// Refuse-once to deny needs a repeat rate under this share.
    pub repeat_below: f64,
    /// A false-positive rate over this share demotes a rule one step.
    pub demote_false_positive: f64,
    /// A p95 delay over this many milliseconds demotes a rule one step.
    pub demote_delay_ms: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            min_fires: 200,
            min_demote_fires: 20,
            adoption_below: 0.30,
            false_positive_below: 0.05,
            median_latency_ms: 400.0,
            ready_above: 0.95,
            repeat_below: 0.10,
            demote_false_positive: 0.10,
            demote_delay_ms: 1_000.0,
        }
    }
}

/// One rule's events in the window.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleStats {
    pub fires: u64,
    pub suppressed: u64,
    pub follow_ups: u64,
    pub repeats: u64,
    pub false_positives: u64,
}

fn share(part: u64, whole: u64) -> Option<f64> {
    (whole > 0).then(|| count_f64(part) / count_f64(whole))
}

/// An event count as a float; counts past `u32::MAX` do not occur in a seven-day log cut to a megabyte per workspace.
fn count_f64(count: u64) -> f64 {
    f64::from(u32::try_from(count).unwrap_or(u32::MAX))
}

impl RuleStats {
    /// The share of fires whose next call used the LSP tool.
    #[must_use]
    pub fn adoption(&self) -> Option<f64> {
        share(self.follow_ups, self.fires)
    }

    /// The share of fires whose next call repeated the search or read.
    #[must_use]
    pub fn repeat_rate(&self) -> Option<f64> {
        share(self.repeats, self.fires)
    }

    /// The share of fires that were wrong to advise.
    #[must_use]
    pub fn false_positive_rate(&self) -> Option<f64> {
        share(self.false_positives, self.fires)
    }

    fn add(&mut self, event: &str) {
        let slot = match event {
            "fire" => &mut self.fires,
            "suppressed" => &mut self.suppressed,
            "follow-up" => &mut self.follow_ups,
            "repeat" => &mut self.repeats,
            "false-positive" => &mut self.false_positives,
            _ => return,
        };
        *slot = slot.saturating_add(1);
    }
}

/// What the fold knows beyond the hook's own counters; `None` is unknown and counts as unmet.
#[derive(Debug, Default, Clone, Copy)]
pub struct Evidence {
    pub median_latency_ms: Option<f64>,
    pub delay_p95_ms: Option<f64>,
    pub ready_share: Option<f64>,
    /// The user signed the move to deny off in the PR that flips it.
    pub signed_off: bool,
}

/// What the fold says about one rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    /// The step the rule runs at after the fold: lower than it ran at when it was demoted.
    pub step: Step,
    /// The step the rule may be promoted to now, when every entry condition holds.
    pub eligible_for: Option<Step>,
    pub demoted: bool,
    /// Each condition that is unmet or unknown, or the reason for a demotion.
    pub reasons: Vec<String>,
}

fn below(value: Option<f64>, limit: f64) -> bool {
    value.is_some_and(|number| number < limit)
}

/// Judges one rule that runs at `step`.
#[must_use]
pub fn fold(step: Step, stats: &RuleStats, evidence: Evidence, limits: Thresholds) -> Verdict {
    let mut reasons = Vec::new();
    let enough = stats.fires >= limits.min_demote_fires;
    let false_positives = enough
        && stats
            .false_positive_rate()
            .is_some_and(|rate| rate > limits.demote_false_positive);
    let slow = evidence
        .delay_p95_ms
        .is_some_and(|delay| delay > limits.demote_delay_ms);

    if step > Step::Nudge && (false_positives || slow) {
        if false_positives {
            reasons.push("false-positive rate over the demotion limit".to_owned());
        }
        if slow {
            reasons.push("p95 delay over the demotion limit".to_owned());
        }

        return Verdict {
            step: step.below(),
            eligible_for: None,
            demoted: true,
            reasons,
        };
    }

    let mut unmet = |held: bool, text: &str| {
        if !held {
            reasons.push(text.to_owned());
        }
        held
    };
    let eligible_for = match step {
        Step::Nudge => {
            let checks = [
                unmet(
                    stats.fires >= limits.min_fires,
                    "fewer fires than the sample needs",
                ),
                unmet(
                    below(stats.adoption(), limits.adoption_below),
                    "adoption not under the limit",
                ),
                unmet(
                    below(stats.false_positive_rate(), limits.false_positive_below),
                    "false-positive rate not under the limit",
                ),
                unmet(
                    below(evidence.median_latency_ms, limits.median_latency_ms),
                    "median tool latency unknown or over the limit",
                ),
                unmet(
                    evidence
                        .ready_share
                        .is_some_and(|ready| ready > limits.ready_above),
                    "server ready share unknown or under the limit",
                ),
            ];
            checks.iter().all(|held| *held).then_some(Step::RefuseOnce)
        }
        Step::RefuseOnce => {
            let checks = [
                unmet(
                    stats.fires >= limits.min_fires,
                    "fewer fires than the sample needs",
                ),
                unmet(
                    below(stats.repeat_rate(), limits.repeat_below),
                    "repeat rate not under the limit",
                ),
                unmet(evidence.signed_off, "no sign-off for deny"),
            ];
            checks.iter().all(|held| *held).then_some(Step::Deny)
        }
        Step::Deny => None,
    };

    Verdict {
        step,
        eligible_for,
        demoted: false,
        reasons,
    }
}

#[derive(Debug, Deserialize)]
struct RuleLine {
    kind: Option<String>,
    at: Option<f64>,
    rule: Option<String>,
    event: Option<String>,
}

/// One rule event of one workspace, or none for a line that is not one.
fn each_line<Row: for<'de> Deserialize<'de>>(lines: &[u8], mut handle: impl FnMut(Row)) {
    for bytes in lines.split(|byte| *byte == b'\n') {
        if let Ok(row) = serde_json::from_slice::<Row>(bytes) {
            handle(row);
        }
    }
}

/// Counters per rule, in the display window and in the fold's window.
#[derive(Debug, Default)]
struct Folded {
    shown: BTreeMap<String, RuleStats>,
    judged: BTreeMap<String, RuleStats>,
}

fn fold_events(logs: &dyn store::Logs, names: &[String], since: f64, now: f64) -> Folded {
    let mut out = Folded::default();

    for name in names {
        // the verdicts judge the last week, whatever window is shown
        let lines = logs.lines_since("lsp-rules", name, to_i64(since.min(now - WINDOW_MS)));

        each_line(&lines, |row: RuleLine| {
            let (Some("lsp-rule"), Some(at), Some(rule), Some(event)) =
                (row.kind.as_deref(), row.at, row.rule, row.event)
            else {
                return;
            };

            if at >= since {
                out.shown.entry(rule.clone()).or_default().add(&event);
            }
            if at >= now - WINDOW_MS {
                out.judged.entry(rule).or_default().add(&event);
            }
        });
    }

    out
}

/// What a week of calls cost: text searches and the characters of long reads.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Week {
    pub text_searches: u64,
    pub long_read_chars: f64,
}

#[derive(Debug, Deserialize)]
struct CallLine {
    kind: Option<String>,
    at: Option<f64>,
    event: Option<String>,
    tool: Option<String>,
    label: Option<String>,
    out: Option<f64>,
}

fn is_text_search(call: &CallLine) -> bool {
    match call.tool.as_deref() {
        Some("Grep") => true,
        Some("Bash") => call.label.as_deref().is_some_and(|label| {
            let mut words = label.split(' ');

            matches!(words.next(), Some("rg" | "grep" | "egrep")) || (label.starts_with("git grep"))
        }),
        _ => false,
    }
}

/// The week ending `now` and the week before it, from the `claude` call records.
fn weekly(logs: &dyn store::Logs, names: &[String], now: f64) -> (Week, Week) {
    let (mut before, mut after) = (Week::default(), Week::default());

    for name in names {
        let lines = logs.lines_since("history", name, to_i64(2.0_f64.mul_add(-WINDOW_MS, now)));

        each_line(&lines, |call: CallLine| {
            let (Some("claude"), Some("PostToolUse"), Some(at)) =
                (call.kind.as_deref(), call.event.as_deref(), call.at)
            else {
                return;
            };
            let week = if at >= now - WINDOW_MS {
                &mut after
            } else if at >= 2.0_f64.mul_add(-WINDOW_MS, now) {
                &mut before
            } else {
                return;
            };

            if is_text_search(&call) {
                week.text_searches = week.text_searches.saturating_add(1);
            }
            if call.tool.as_deref() == Some("Read")
                && call.out.is_some_and(|chars| chars >= LONG_READ_CHARS)
            {
                week.long_read_chars += call.out.unwrap_or(0.0);
            }
        });
    }

    (before, after)
}

/// The step each rule runs at and the rules whose deny the user signed off, from `<meta>/lsp-steps.json`.
fn configured(meta: &Path) -> (BTreeMap<String, Step>, Vec<String>) {
    let stored: Value = fs::read_to_string(meta.join("lsp-steps.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let steps = stored
        .get("steps")
        .and_then(Value::as_object)
        .map_or_default(|map| {
            map.iter()
                .filter_map(|(rule, step)| Some((rule.clone(), Step::parse(step.as_str()?)?)))
                .collect()
        });
    let signed = stored
        .get("signedOff")
        .and_then(Value::as_array)
        .map_or_default(|list| {
            list.iter()
                .filter_map(|rule| rule.as_str().map(str::to_owned))
                .collect()
        });

    (steps, signed)
}

/// One row of the report.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    rule: String,
    #[serde(flatten)]
    stats: RuleStats,
    adoption: Option<f64>,
    false_positive_rate: Option<f64>,
    verdict: Verdict,
}

fn percent(value: Option<f64>) -> String {
    value.map_or_else(|| "-".to_owned(), |share| format!("{:.0}%", share * 100.0))
}

fn text(rows: &[Row], before: Week, after: Week) -> String {
    let mut out = vec![
        "rule             step         fires  quiet  follow  repeat  wrong  adopt  verdict"
            .to_owned(),
    ];

    for row in rows {
        let verdict = if row.verdict.demoted {
            "demoted".to_owned()
        } else {
            row.verdict.eligible_for.map_or_else(
                || "hold".to_owned(),
                |step| format!("eligible for {step:?}"),
            )
        };

        out.push(format!(
            "{:<16} {:<12} {:>5}  {:>5}  {:>6}  {:>6}  {:>5}  {:>5}  {}",
            row.rule,
            format!("{:?}", row.verdict.step),
            row.stats.fires,
            row.stats.suppressed,
            row.stats.follow_ups,
            row.stats.repeats,
            row.stats.false_positives,
            percent(row.adoption),
            verdict,
        ));
        for reason in &row.verdict.reasons {
            out.push(format!("  - {reason}"));
        }
    }
    if rows.is_empty() {
        out.push(
            "no rule events yet (the nudge is off unless OVERBRIDGE_LSP_NUDGE is set)".to_owned(),
        );
    }

    out.push(String::new());
    out.push("week over week (previous / this)".to_owned());
    out.push(format!(
        "  text searches        {} / {}",
        before.text_searches, after.text_searches
    ));
    out.push(format!(
        "  long read characters {:.0} / {:.0}",
        before.long_read_chars, after.long_read_chars
    ));
    out.push("servers: no language server host yet".to_owned());

    out.join("\n")
}

/// The `--by lsp` report for `ws` (every workspace when none) over the window starting at `since`; `now` is epoch milliseconds.
/// Without `ws`, it also refreshes the marker the hook reads.
///
/// # Errors
/// The JSON form fails to serialise.
pub fn report(
    meta: &Path,
    logs: &dyn store::Logs,
    ws: Option<&str>,
    (since, now): (f64, f64),
    json: bool,
) -> Result<String, HistoryError> {
    let rule_names = ws.map_or_else(|| logs.workspaces("lsp-rules"), |one| vec![one.to_owned()]);
    let call_names = ws.map_or_else(|| logs.workspaces("history"), |one| vec![one.to_owned()]);
    let folded = fold_events(logs, &rule_names, since, now);
    let (steps, signed) = configured(meta);
    let limits = Thresholds::default();
    let mut verdicts = BTreeMap::new();

    let rules = folded.judged.keys().chain(folded.shown.keys());

    for rule in rules {
        let stats = folded.judged.get(rule).copied().unwrap_or_default();
        let step = steps.get(rule).copied().unwrap_or(Step::Nudge);
        let evidence = Evidence {
            signed_off: signed.contains(rule),
            ..Evidence::default()
        };

        verdicts.insert(rule.clone(), fold(step, &stats, evidence, limits));
    }

    if ws.is_none() {
        let marker: BTreeMap<&String, Value> = verdicts
            .iter()
            .map(|(rule, verdict)| {
                (
                    rule,
                    json!({"step": verdict.step, "eligibleFor": verdict.eligible_for, "demoted": verdict.demoted}),
                )
            })
            .collect();

        drop(fs::write(
            meta.join(MARKER),
            json!({"at": now, "rules": marker}).to_string(),
        ));
    }

    let rows: Vec<Row> = folded
        .shown
        .iter()
        .filter_map(|(rule, stats)| {
            Some(Row {
                rule: rule.clone(),
                stats: *stats,
                adoption: stats.adoption(),
                false_positive_rate: stats.false_positive_rate(),
                verdict: verdicts.get(rule)?.clone(),
            })
        })
        .collect();
    let (before, after) = weekly(logs, &call_names, now);

    if json {
        return Ok(serde_json::to_string_pretty(&json!({
            "rules": rows,
            "weekly": {"previous": before, "current": after},
            "servers": [],
        }))?);
    }

    Ok(text(&rows, before, after))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn stats(fires: u64, follow_ups: u64, repeats: u64, false_positives: u64) -> RuleStats {
        RuleStats {
            fires,
            suppressed: 0,
            follow_ups,
            repeats,
            false_positives,
        }
    }

    fn ready() -> Evidence {
        Evidence {
            median_latency_ms: Some(120.0),
            delay_p95_ms: Some(300.0),
            ready_share: Some(0.99),
            signed_off: false,
        }
    }

    #[test]
    fn a_nudge_that_is_ignored_and_accurate_may_become_refuse_once() {
        let verdict = fold(
            Step::Nudge,
            &stats(250, 40, 20, 5),
            ready(),
            Thresholds::default(),
        );

        assert_eq!(verdict.eligible_for, Some(Step::RefuseOnce));
        assert_eq!(verdict.reasons, Vec::<String>::new());
    }

    #[test]
    fn each_unmet_entry_condition_blocks_the_promotion() {
        let limits = Thresholds::default();
        let cases = [
            (stats(199, 0, 0, 0), ready(), "fewer fires"),
            (stats(250, 100, 0, 0), ready(), "adoption"),
            (stats(250, 10, 0, 20), ready(), "false-positive"),
            (
                stats(250, 10, 0, 0),
                Evidence {
                    median_latency_ms: None,
                    ..ready()
                },
                "latency",
            ),
            (
                stats(250, 10, 0, 0),
                Evidence {
                    ready_share: Some(0.90),
                    ..ready()
                },
                "ready",
            ),
        ];

        for (counts, evidence, word) in cases {
            let verdict = fold(Step::Nudge, &counts, evidence, limits);

            assert_eq!(verdict.eligible_for, None, "{word}");
            assert!(
                verdict.reasons.iter().any(|reason| reason.contains(word)),
                "{word}"
            );
        }
    }

    #[test]
    fn deny_needs_a_low_repeat_rate_and_a_sign_off() {
        let limits = Thresholds::default();
        let compliant = stats(300, 0, 10, 0);

        assert_eq!(
            fold(Step::RefuseOnce, &compliant, ready(), limits).eligible_for,
            None
        );
        assert_eq!(
            fold(
                Step::RefuseOnce,
                &compliant,
                Evidence {
                    signed_off: true,
                    ..ready()
                },
                limits
            )
            .eligible_for,
            Some(Step::Deny)
        );
        assert_eq!(
            fold(
                Step::RefuseOnce,
                &stats(300, 0, 60, 0),
                Evidence {
                    signed_off: true,
                    ..ready()
                },
                limits
            )
            .eligible_for,
            None
        );
    }

    #[test]
    fn false_positives_or_delay_demote_one_step() {
        let limits = Thresholds::default();
        let noisy = fold(Step::Deny, &stats(100, 0, 0, 15), ready(), limits);
        let slow = fold(
            Step::RefuseOnce,
            &stats(100, 0, 0, 0),
            Evidence {
                delay_p95_ms: Some(1_500.0),
                ..ready()
            },
            limits,
        );
        let few = fold(Step::RefuseOnce, &stats(10, 0, 0, 5), ready(), limits);
        let floor = fold(Step::Nudge, &stats(100, 0, 0, 50), ready(), limits);

        assert_eq!((noisy.step, noisy.demoted), (Step::RefuseOnce, true));
        assert_eq!((slow.step, slow.demoted), (Step::Nudge, true));
        assert_eq!((few.step, few.demoted), (Step::RefuseOnce, false));
        assert_eq!((floor.step, floor.demoted), (Step::Nudge, false));
    }

    #[test]
    fn the_report_folds_the_logs_and_writes_the_marker() {
        let meta = tempfile::tempdir().unwrap();
        let dir = meta.path().join("lsp-rules");
        fs::create_dir_all(&dir).unwrap();
        let events = [
            (100.0, "symbol-grep", "fire"),
            (110.0, "symbol-grep", "follow-up"),
            (200.0, "symbol-grep", "fire"),
            (210.0, "symbol-grep", "repeat"),
            (220.0, "symbol-grep", "false-positive"),
            (230.0, "symbol-grep", "suppressed"),
            (240.0, "whole-file-read", "fire"),
        ];
        let lines: Vec<String> = events
            .iter()
            .map(|(at, rule, event)| {
                json!({"kind": "lsp-rule", "at": at, "rule": rule, "event": event, "lang": "rust"})
                    .to_string()
            })
            .collect();
        fs::write(dir.join("ws.jsonl"), lines.join("\n")).unwrap();

        let out = report(
            meta.path(),
            &store::Files(meta.path()),
            None,
            (0.0, 1_000.0),
            true,
        )
        .unwrap();
        let parsed: Value = serde_json::from_str(&out).unwrap();
        let symbol = &parsed["rules"][0];

        assert_eq!(symbol["rule"], "symbol-grep");
        assert_eq!(
            (
                symbol["fires"].clone(),
                symbol["followUps"].clone(),
                symbol["repeats"].clone(),
                symbol["falsePositives"].clone(),
                symbol["suppressed"].clone()
            ),
            (json!(2), json!(1), json!(1), json!(1), json!(1))
        );
        assert_eq!(symbol["adoption"], json!(0.5));
        assert_eq!(parsed["rules"][1]["rule"], "whole-file-read");

        let marker: Value =
            serde_json::from_str(&fs::read_to_string(meta.path().join(MARKER)).unwrap()).unwrap();

        assert_eq!(marker["rules"]["symbol-grep"]["step"], "nudge");
        assert_eq!(marker["rules"]["symbol-grep"]["eligibleFor"], Value::Null);
    }

    #[test]
    fn the_weekly_comparison_counts_searches_and_long_reads() {
        let meta = tempfile::tempdir().unwrap();
        let dir = meta.path().join("history");
        fs::create_dir_all(&dir).unwrap();
        let day: f64 = 24.0 * 3_600_000.0;
        let now = 20.0 * day;
        let call = |at: f64, tool: &str, label: &str, out: f64| {
            json!({"kind": "claude", "at": at, "event": "PostToolUse", "tool": tool, "label": label, "out": out}).to_string()
        };
        let lines = [
            call(day.mul_add(-10.0, now), "Bash", "rg -n", 5.0),
            call(day.mul_add(-10.0, now), "Read", "", 50_000.0),
            call(now - day, "Bash", "rg -n", 5.0),
            call(now - day, "Bash", "git grep -n", 5.0),
            call(now - day, "Grep", "", 5.0),
            call(now - day, "Bash", "ls", 5.0),
            call(now - day, "Read", "", 13_000.0),
            call(now - day, "Read", "", 900.0),
        ];
        fs::write(dir.join("ws.jsonl"), lines.join("\n")).unwrap();

        let (before, after) = weekly(&store::Files(meta.path()), &["ws".to_owned()], now);

        assert_eq!(
            before,
            Week {
                text_searches: 1,
                long_read_chars: 50_000.0
            }
        );
        assert_eq!(
            after,
            Week {
                text_searches: 3,
                long_read_chars: 13_000.0
            }
        );
    }
}
