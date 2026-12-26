//! The text of `overbridge history`: the summary, stage, command and repo lines.
//!
//! Numbers print the way JavaScript prints them (`toFixed`, `Math.round`, `String`), to keep the text byte-equal to the goldens.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use serde_json::Value;

use crate::human;
use crate::num::{js_str, round_js, to_fixed};
use crate::prices::CostTotals;
use crate::summary::{GroupTally, Summary};

/// Reads a number field of a JSON row; a missing one is 0.
#[must_use]
pub(crate) fn field(row: &Value, key: &str) -> f64 {
    row.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Reads a string field of a JSON row; a missing one is empty.
#[must_use]
pub(crate) fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// `string` padded on the left to `width`, as JavaScript `padStart` does.
#[must_use]
pub(crate) fn pad_start(string: &str, width: usize) -> String {
    let size = string.chars().count();
    format!("{}{string}", " ".repeat(width.saturating_sub(size)))
}

/// `string` padded on the right to `width`, as JavaScript `padEnd` does.
#[must_use]
pub(crate) fn pad_end(string: &str, width: usize) -> String {
    let size = string.chars().count();
    format!("{string}{}", " ".repeat(width.saturating_sub(size)))
}

/// The first `size` characters, as JavaScript `slice(0, size)` does.
#[must_use]
pub(crate) fn cut(string: &str, size: usize) -> String {
    string.chars().take(size).collect()
}

/// `1h05m`, `4m12s`, `3.4s`, `120ms`: the shortest honest form of a duration.
#[must_use]
pub(crate) fn duration(ms: f64) -> String {
    if ms < 1000.0 {
        return format!("{}ms", js_str(round_js(ms)));
    }
    if ms < 10_000.0 {
        return format!("{}s", to_fixed(ms / 1000.0, 1));
    }
    let string = round_js(ms / 1000.0);
    if string < 60.0 {
        return format!("{}s", js_str(string));
    }
    let meta = (string / 60.0).floor();
    if meta < 60.0 {
        return format!("{}m{:0>2}s", js_str(meta), js_str(string % 60.0));
    }
    format!(
        "{}h{:0>2}m",
        js_str((meta / 60.0).floor()),
        js_str(meta % 60.0)
    )
}

/// Check estimate durations: `45s`, `4m12s`, `1h05m`.
#[must_use]
pub(crate) fn clock(ms: f64) -> String {
    let secs = round_js((ms / 1000.0).max(0.0));
    if secs < 60.0 {
        return format!("{}s", js_str(secs));
    }
    let mins = (secs / 60.0).floor();
    if mins < 60.0 {
        format!("{}m{:0>2}s", js_str(mins), js_str(secs % 60.0))
    } else {
        format!(
            "{}h{:0>2}m",
            js_str((mins / 60.0).floor()),
            js_str(mins % 60.0)
        )
    }
}

/// Tokens as `850`, `3.4k`, `12k`, `1.2M`; `-` when unknown.
#[must_use]
pub(crate) fn token_text(size: Option<f64>) -> String {
    let Some(size) = size else {
        return "-".to_owned();
    };
    let sign = if size < 0.0 { "-" } else { "" };
    let abs = size.abs();
    if abs < 1000.0 {
        js_str(size)
    } else if abs < 10_000.0 {
        format!("{sign}{}k", to_fixed(abs / 1000.0, 1))
    } else if abs < 1_000_000.0 {
        format!("{}k", js_str(round_js(size / 1000.0)))
    } else {
        format!("{sign}{}M", to_fixed(abs / 1_000_000.0, 1))
    }
}

/// What a call added, signed (`+3.4k`), for a column; `-` when unknown.
#[must_use]
pub(crate) fn added_text(added: Option<f64>) -> String {
    added.map_or_else(
        || "-".to_owned(),
        |lhs| format!("+{}", token_text(Some(lhs))),
    )
}

/// `5m`, `3h`, `2d`: how long ago, for a table.
#[must_use]
pub(crate) fn ago(ms: f64) -> String {
    let meta = (ms / 60_000.0).floor().max(0.0);
    if meta < 60.0 {
        format!("{}m", js_str(meta))
    } else if meta < 1440.0 {
        format!("{}h", js_str((meta / 60.0).floor()))
    } else {
        format!("{}d", js_str((meta / 1440.0).floor()))
    }
}

/// The share of `part` in `whole`, in percent to one decimal.
#[must_use]
pub(crate) fn percent(part: f64, whole: f64) -> f64 {
    if whole > 0.0 {
        round_js(part / whole * 1000.0) / 10.0
    } else {
        0.0
    }
}

/// `12.4%`.
#[must_use]
pub(crate) fn pct(part: f64, whole: f64) -> String {
    format!("{}%", to_fixed(percent(part, whole), 1))
}

/// `1.2M`, `34.5k`, `812`: a token count.
#[must_use]
pub(crate) fn format_tokens(size: f64) -> String {
    if size >= 1e6 {
        format!("{}M", to_fixed(size / 1e6, 1))
    } else if size >= 1e4 {
        format!("{}k", to_fixed(size / 1e3, 1))
    } else {
        js_str(round_js(size))
    }
}

/// `$1.23`, `<$0.01`, or `n/a`.
#[must_use]
pub(crate) fn format_usd(usd: Option<f64>) -> String {
    match usd {
        None => "n/a".to_owned(),
        Some(usage) if usage > 0.0 && usage < 0.01 => "<$0.01".to_owned(),
        Some(usage) => format!("${}", to_fixed(usage, 2)),
    }
}

/// `$1.23` plus a note when some turns had no price.
#[must_use]
pub(crate) fn cost_label(ch: &CostTotals) -> String {
    if ch.priced <= 0.0 {
        return "n/a".to_owned();
    }
    if ch.unpriced > 0.0 {
        format!(
            "{} (+{} unpriced)",
            format_usd(Some(ch.usd)),
            js_str(ch.unpriced)
        )
    } else {
        format_usd(Some(ch.usd))
    }
}

fn plural(size: f64, word: &str) -> String {
    format!(
        "{} {word}{}",
        js_str(size),
        if (size - 1.0).abs() < f64::EPSILON {
            ""
        } else {
            "s"
        }
    )
}

/// `s` when `n` is not 1.
fn s_of(size: f64) -> &'static str {
    if (size - 1.0).abs() < f64::EPSILON {
        ""
    } else {
        "s"
    }
}

/// A stage's words, such as `CI fixes`; a stage this build does not know shows as recorded.
#[must_use]
pub(crate) fn stage_label(stage: &str) -> &str {
    match stage {
        "check" => "local check",
        "check-fix" => "check fixes",
        "mob-review" => "mob review",
        "review-fix" => "review fixes",
        "pr" => "PR",
        "ci" => "CI",
        "ci-fix" => "CI fixes",
        "ai-review" => "AI review",
        "ai-fix" => "AI fixes",
        "human-review" => "human review",
        "human-fix" => "human fixes",
        "sync-main" => "sync main",
        other => other,
    }
}

/// One line per stage: entries, wall time and its share, turns, tokens, cost, checks and the time spent waiting on others.
#[must_use]
pub(crate) fn stage_table_lines(stages: &[Value]) -> Vec<String> {
    let wall: f64 = stages.iter().map(|string| field(string, "wallMs")).sum();
    stages
        .iter()
        .map(|string| {
            let cost = field(string, "costUsd") + field(string, "subagentCostUsd");
            let checks = field(string, "checks");
            let checks = if checks == 0.0 {
                String::new()
            } else {
                let failed = field(string, "checkFailures");
                format!(
                    "  {} check{}{}",
                    js_str(checks),
                    s_of(checks),
                    if failed == 0.0 {
                        String::new()
                    } else {
                        format!(" ({} failed)", js_str(failed))
                    }
                )
            };
            let reentries = field(string, "reentries");
            let cache = field(string, "cacheReadTokens")
                + field(string, "cacheCreateTokens")
                + field(string, "subagentCacheTokens");
            let real = (field(string, "inputTokens")
                + field(string, "outputTokens")
                + field(string, "subagentTokens")
                - cache)
                .max(0.0);
            format!(
                "{} {}{} {} {}  {} turns {}  {} real {} cache{}{}  wait {}",
                pad_end(stage_label(text(string, "stage")), 13),
                pad_start(&format!("{}×", js_str(field(string, "entries"))), 4),
                if reentries == 0.0 {
                    "     ".to_owned()
                } else {
                    format!(" (+{})", js_str(reentries))
                },
                pad_start(&duration(field(string, "wallMs")), 7),
                pad_start(&pct(field(string, "wallMs"), wall), 5),
                pad_start(&js_str(field(string, "turns")), 4),
                pad_start(&duration(field(string, "turnMs")), 7),
                pad_start(&format_tokens(real), 6),
                pad_start(&format_tokens(cache), 6),
                if cost > 0.0 {
                    format!("  {}", format_usd(Some(cost)))
                } else {
                    String::new()
                },
                checks,
                duration(field(string, "externalWaitMs")),
            )
        })
        .collect()
}

/// One line per case: source, rule, count, workspaces hit and when it was last seen.
#[must_use]
pub(crate) fn denial_table_lines(rows: &[Value], now: f64) -> Vec<String> {
    rows.iter()
        .map(|rec| {
            let spaces = rec
                .get("workspaces")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            format!(
                "{} {} {}  {}  last {}",
                pad_end(text(rec, "source"), 10),
                pad_end(&cut(text(rec, "rule"), 56), 56),
                pad_start(&format!("{}×", js_str(field(rec, "count"))), 6),
                pad_start(&format!("{spaces} ws"), 6),
                ago(now - field(rec, "lastAt")),
            )
        })
        .collect()
}

/// Check groups, slowest first, then by name.
fn top_groups(string: &Summary) -> Vec<(&str, &GroupTally)> {
    let mut groups: Vec<(&str, &GroupTally)> = string.groups.iter().collect();
    groups.sort_by(|(ka, lhs), (kb, second)| {
        second
            .tally
            .ms
            .total_cmp(&lhs.tally.ms)
            .then_with(|| crate::repos::locale_compare(ka, kb))
    });
    groups
}

/// The involvement lines of a summary, or none when there was none.
fn human_lines(hours: &human::Stats) -> Vec<String> {
    if hours.prompts == 0.0 && hours.questions_asked == 0.0 && hours.permissions_asked == 0.0 {
        return Vec::new();
    }
    let measured = if hours.measured > 0.0 {
        let mean = round_js(hours.chars / hours.measured);
        format!(
            ", {} chars, mean {}, longest {}",
            js_str(hours.chars),
            js_str(mean),
            js_str(hours.max_chars)
        )
    } else {
        String::new()
    };
    let mut lines = vec![format!(
        "human    {}{}{measured}",
        plural(hours.prompts, "prompt"),
        if hours.auto > 0.0 {
            format!(" (+{} automated)", js_str(hours.auto))
        } else {
            String::new()
        }
    )];
    if hours.measured > 0.0 {
        let labels = ["≤20", "≤100", "≤500", "≤2000", ">2000"];
        let parts: Vec<String> = labels
            .iter()
            .zip(hours.buckets.iter())
            .map(|(line, size)| format!("{line} {}", js_str(*size)))
            .collect();
        lines.push(format!("lengths  {}", parts.join("  ")));
    }
    lines.push(format!(
        "asked    questions {} ({} answered, {} declined)  permissions {} ({} allowed, {} declined)",
        js_str(hours.questions_asked),
        js_str(hours.questions_answered),
        js_str(hours.questions_declined),
        js_str(hours.permissions_asked),
        js_str(hours.permissions_answered),
        js_str(hours.permissions_declined),
    ));
    lines
}

/// Plain-text token lines: input, output, cache and context sizes.
fn token_lines(string: &Summary) -> Vec<String> {
    let item = &string.tokens;
    let lhs = &item.totals;
    let all = lhs.input + lhs.cache_create + lhs.cache_read;
    let hit = if all > 0.0 {
        format!("{}%", to_fixed(lhs.cache_read / all * 100.0, 1))
    } else {
        "n/a".to_owned()
    };
    let mean = if item.turns > 0.0 {
        item.context_sum / item.turns
    } else {
        0.0
    };
    vec![
        format!(
            "  tokens   in {}  out {} (thinking {})  cache write {}  cache read {}  hit rate {hit}",
            format_tokens(lhs.input),
            format_tokens(lhs.output),
            format_tokens(lhs.thinking),
            format_tokens(lhs.cache_create),
            format_tokens(lhs.cache_read),
        ),
        format!(
            "  context  mean {} per turn, peak {}; {} API call{} in {} turn{}{}",
            format_tokens(mean),
            format_tokens(item.peak_context),
            js_str(lhs.calls),
            s_of(lhs.calls),
            js_str(item.turns),
            s_of(item.turns),
            if item.sidechain_calls > 0.0 {
                format!(", {} by subagents", js_str(item.sidechain_calls))
            } else {
                String::new()
            },
        ),
    ]
}

/// Plain-text cost, compaction and subagent lines for a summary; empty when there is nothing to say.
fn extra_lines(summary: &Summary) -> Vec<String> {
    let mut lines = Vec::new();
    let cost = &summary.cost;
    let turns = cost.priced + cost.unpriced;
    if turns > 0.0 {
        let per = if cost.priced > 0.0 {
            format!(", ${} per priced turn", to_fixed(cost.usd / cost.priced, 3))
        } else {
            String::new()
        };
        lines.push(format!(
            "  cost     {} over {}{per}",
            cost_label(cost),
            plural(turns, "turn")
        ));
    }
    let compaction = &summary.compaction;
    if compaction.count > 0.0 {
        let mean = |total: f64| {
            if compaction.measured > 0.0 {
                format_tokens(total / compaction.measured)
            } else {
                "n/a".to_owned()
            }
        };
        let gap = if compaction.gaps > 0.0 {
            format!(
                "{} turns between",
                to_fixed(compaction.gap_turns / compaction.gaps, 1)
            )
        } else {
            "no gap yet".to_owned()
        };
        lines.push(format!(
            "  compact  {}× ({} auto, {} manual), context {} → {} mean, {gap}",
            js_str(compaction.count),
            js_str(compaction.auto),
            js_str(compaction.manual),
            mean(compaction.before_sum),
            mean(compaction.after_sum),
        ));
    }
    let fan = &summary.subagents;
    if fan.tally.count > 0.0 {
        let tokens = &fan.tokens;
        lines.push(format!(
            "  subagent {}, {} (side by side), {} real and {} cache tokens over {} measured, cost {}",
            plural(fan.tally.count, "run"),
            duration(fan.tally.ms),
            format_tokens(tokens.input + tokens.output),
            format_tokens(tokens.cache_create + tokens.cache_read),
            js_str(fan.measured),
            cost_label(&fan.cost),
        ));
    }
    lines
}

/// Plain-text lines for one workspace: the Claude split, then the check runs by class.
#[must_use]
pub(crate) fn summary_lines(
    ws: &str,
    sum: &Summary,
    stages: &[Value],
    denials: &[Value],
    now: f64,
) -> Vec<String> {
    let active = sum.model_ms + sum.tool_ms + sum.blocked_ms + sum.idle_ms;
    let check_ms: f64 = sum.checks.iter().map(|(_, ch)| ch.tally.ms).sum();
    let mut lines = vec![
        format!(
            "{ws}: {}, {} in turns",
            plural(sum.turns, "turn"),
            duration(sum.turn_ms)
        ),
        format!(
            "  claude   model {} ({})  tools {} ({})  blocked {} ({}: permission {} {}×, questions {} {}×)  idle {} ({}){}",
            duration(sum.model_ms),
            pct(sum.model_ms, active),
            duration(sum.tool_ms),
            pct(sum.tool_ms, active),
            duration(sum.blocked_ms),
            pct(sum.blocked_ms, active),
            duration(sum.permission_ms),
            js_str(sum.permissions),
            duration(sum.question_ms),
            js_str(sum.questions),
            duration(sum.idle_ms),
            pct(sum.idle_ms, active),
            if sum.away_ms > 0.0 {
                format!("  away {}", duration(sum.away_ms))
            } else {
                String::new()
            },
        ),
        format!(
            "  turns    {}, {} per turn, most {}{}{}",
            plural(sum.tool_calls, "tool call"),
            if sum.turns > 0.0 {
                to_fixed(sum.tool_calls / sum.turns, 1)
            } else {
                "0".to_owned()
            },
            js_str(sum.max_calls_per_turn),
            if sum.tool_failures > 0.0 {
                format!(", {} failed", js_str(sum.tool_failures))
            } else {
                String::new()
            },
            if sum.interrupted > 0.0 {
                format!(", {} interrupted", plural(sum.interrupted, "turn"))
            } else {
                String::new()
            },
        ),
    ];
    lines.extend(
        human_lines(&sum.human)
            .into_iter()
            .map(|line| format!("  {line}")),
    );
    if sum.tokens.totals.calls > 0.0 {
        lines.extend(token_lines(sum));
    }
    lines.extend(extra_lines(sum));

    let mut tools: Vec<_> = sum.tools.iter().collect();
    tools.sort_by(|(_, left), (_, right)| right.ms.total_cmp(&left.ms));
    if !tools.is_empty() {
        let parts: Vec<String> = tools
            .iter()
            .take(5)
            .map(|(item, value)| format!("{item} {}× {}", js_str(value.count), duration(value.ms)))
            .collect();
        lines.push(format!("  tools    {}", parts.join("  ")));
    }
    for (group, check) in top_groups(sum) {
        lines.push(format!(
            "  check    {group} {}× {} ({}){}, queued {}",
            js_str(check.tally.count),
            duration(check.tally.ms),
            pct(check.tally.ms, check_ms),
            match (check.failed > 0.0, check.gave_up > 0.0) {
                (true, true) => format!(
                    " ({} failed, {} gave up)",
                    js_str(check.failed),
                    js_str(check.gave_up)
                ),
                (true, false) => format!(" ({} failed)", js_str(check.failed)),
                (false, true) => format!(" ({} gave up)", js_str(check.gave_up)),
                (false, false) => String::new(),
            },
            duration(check.queued_ms),
        ));
    }
    lines.extend(
        stage_table_lines(stages)
            .into_iter()
            .map(|line| format!("  stage    {line}")),
    );
    lines.extend(
        denial_table_lines(denials, now)
            .into_iter()
            .map(|line| format!("  denied   {line}")),
    );
    lines
}

/// ` 2 failed` and ` 3 gave up`, each after `sep` and only when above zero.
fn outcome_counts(sep: &str, failed: f64, gave_up: f64) -> String {
    [(failed, "failed"), (gave_up, "gave up")]
        .into_iter()
        .filter(|(count, _)| *count > 0.0)
        .map(|(count, word)| [sep, &js_str(count), " ", word].concat())
        .collect()
}

/// One plain-text line for a command row.
#[must_use]
pub(crate) fn command_line(ch: &Value) -> String {
    let count = field(ch, "count");
    let failed = field(ch, "failed");
    let full = ch
        .get("fulls")
        .and_then(Value::as_array)
        .and_then(|file| file.first())
        .and_then(Value::as_str)
        .filter(|file| !file.is_empty());
    format!(
        "{} {} {} {}× total {} mean {} worst {}{}{}",
        pad_end(text(ch, "label"), 28),
        pad_end(text(ch, "source"), 5),
        pad_end(text(ch, "cls"), 9),
        pad_start(&js_str(count), 5),
        duration(field(ch, "ms")),
        duration(if count > 0.0 {
            field(ch, "ms") / count
        } else {
            0.0
        }),
        duration(field(ch, "maxMs")),
        outcome_counts(" ", failed, field(ch, "gaveUp")),
        full.map_or_else(String::new, |file| format!("  {file}")),
    )
}

/// Plain-text lines for one repo: its check time by group, with each group's share.
#[must_use]
pub(crate) fn repo_lines(rec: &Value) -> Vec<String> {
    let count = field(rec, "count");
    let failed = field(rec, "failed");
    let mut lines = vec![format!(
        "{}: {} check run{}, {} running, {} queued{}",
        text(rec, "repo"),
        js_str(count),
        s_of(count),
        duration(field(rec, "ms")),
        duration(field(rec, "queuedMs")),
        outcome_counts(", ", failed, field(rec, "gaveUp")),
    )];
    let mut groups: Vec<(&String, &Value)> = rec
        .get("groups")
        .and_then(Value::as_object)
        .map_or_default(|grp| grp.iter().collect());
    groups.sort_by(|(ka, lhs), (kb, second)| {
        field(second, "ms")
            .total_cmp(&field(lhs, "ms"))
            .then_with(|| crate::repos::locale_compare(ka, kb))
    });
    for (group, grp) in groups {
        let first = grp
            .get("fulls")
            .and_then(Value::as_array)
            .and_then(|file| file.first())
            .and_then(Value::as_str)
            .unwrap_or_default();
        let gfailed = field(grp, "failed");
        lines.push(format!(
            "  {} {}× {} ({}){}  queued {}  {first}",
            pad_end(group, 14),
            js_str(field(grp, "count")),
            duration(field(grp, "ms")),
            pct(field(grp, "ms"), field(rec, "ms")),
            outcome_counts(" ", gfailed, field(grp, "gaveUp")),
            duration(field(grp, "queuedMs")),
        ));
    }
    lines
}

/// Per-workspace rows added into one list, most refused first.
#[must_use]
pub(crate) fn merge_denials(lists: &[Vec<Value>]) -> Vec<Value> {
    struct Case {
        source: String,
        rule: String,
        count: f64,
        last_at: f64,
        workspaces: BTreeSet<String>,
    }
    let mut cases: Vec<Case> = Vec::new();
    for row in lists.iter().flatten() {
        let (source, rule) = (text(row, "source"), text(row, "rule"));
        let workspaces = row
            .get("workspaces")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned);
        if let Some(ch) = cases
            .iter_mut()
            .find(|ch| ch.source == source && ch.rule == rule)
        {
            ch.count += field(row, "count");
            ch.last_at = ch.last_at.max(field(row, "lastAt"));
            ch.workspaces.extend(workspaces);
        } else {
            cases.push(Case {
                source: source.to_owned(),
                rule: rule.to_owned(),
                count: field(row, "count"),
                last_at: field(row, "lastAt"),
                workspaces: workspaces.collect(),
            });
        }
    }
    cases.sort_by(|lhs, second| -> Ordering {
        second
            .count
            .total_cmp(&lhs.count)
            .then_with(|| second.last_at.total_cmp(&lhs.last_at))
            .then_with(|| crate::reclaims::locale_cmp(&lhs.rule, &second.rule))
    });
    cases
        .into_iter()
        .map(|ch| {
            serde_json::json!({
                "source": ch.source,
                "rule": ch.rule,
                "count": crate::num::num(ch.count),
                "workspaces": ch.workspaces.into_iter().collect::<Vec<_>>(),
                "lastAt": crate::num::num(ch.last_at),
            })
        })
        .collect()
}
