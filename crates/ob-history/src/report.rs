//! The text of `overbridge history`: the summary, stage, command and repo lines (`src/history-report.ts`).
//!
//! Numbers print the way JavaScript prints them (`toFixed`, `Math.round`, `String`), so the text is byte-equal to the TypeScript command's.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use serde_json::Value;

use crate::human::HumanStats;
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

/// `s.padStart(width)`.
#[must_use]
pub(crate) fn pad_start(s: &str, width: usize) -> String {
    let n = s.chars().count();
    format!("{}{s}", " ".repeat(width.saturating_sub(n)))
}

/// `s.padEnd(width)`.
#[must_use]
pub(crate) fn pad_end(s: &str, width: usize) -> String {
    let n = s.chars().count();
    format!("{s}{}", " ".repeat(width.saturating_sub(n)))
}

/// `s.slice(0, n)`.
#[must_use]
pub(crate) fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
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
    let s = round_js(ms / 1000.0);
    if s < 60.0 {
        return format!("{}s", js_str(s));
    }
    let m = (s / 60.0).floor();
    if m < 60.0 {
        return format!("{}m{:0>2}s", js_str(m), js_str(s % 60.0));
    }
    format!("{}h{:0>2}m", js_str((m / 60.0).floor()), js_str(m % 60.0))
}

/// `formatDuration` of the check estimates: `45s`, `4m12s`, `1h05m`.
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

/// `tokenText`: tokens as `850`, `3.4k`, `12k`, `1.2M`; `-` when unknown.
#[must_use]
pub(crate) fn token_text(n: Option<f64>) -> String {
    let Some(n) = n else {
        return "-".to_owned();
    };
    let sign = if n < 0.0 { "-" } else { "" };
    let abs = n.abs();
    if abs < 1000.0 {
        js_str(n)
    } else if abs < 10_000.0 {
        format!("{sign}{}k", to_fixed(abs / 1000.0, 1))
    } else if abs < 1_000_000.0 {
        format!("{}k", js_str(round_js(n / 1000.0)))
    } else {
        format!("{sign}{}M", to_fixed(abs / 1_000_000.0, 1))
    }
}

/// `addedText`: what a call added, signed (`+3.4k`), for a column; `-` when unknown.
#[must_use]
pub(crate) fn added_text(added: Option<f64>) -> String {
    added.map_or_else(|| "-".to_owned(), |a| format!("+{}", token_text(Some(a))))
}

/// `5m`, `3h`, `2d`: how long ago, for a table.
#[must_use]
pub(crate) fn ago(ms: f64) -> String {
    let m = (ms / 60_000.0).floor().max(0.0);
    if m < 60.0 {
        format!("{}m", js_str(m))
    } else if m < 1440.0 {
        format!("{}h", js_str((m / 60.0).floor()))
    } else {
        format!("{}d", js_str((m / 1440.0).floor()))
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
pub(crate) fn format_tokens(n: f64) -> String {
    if n >= 1e6 {
        format!("{}M", to_fixed(n / 1e6, 1))
    } else if n >= 1e4 {
        format!("{}k", to_fixed(n / 1e3, 1))
    } else {
        js_str(round_js(n))
    }
}

/// `formatUsd`: `$1.23`, `<$0.01`, or `n/a`.
#[must_use]
pub(crate) fn format_usd(usd: Option<f64>) -> String {
    match usd {
        None => "n/a".to_owned(),
        Some(u) if u > 0.0 && u < 0.01 => "<$0.01".to_owned(),
        Some(u) => format!("${}", to_fixed(u, 2)),
    }
}

/// `$1.23` plus a note when some turns had no price.
#[must_use]
pub(crate) fn cost_label(c: &CostTotals) -> String {
    if c.priced <= 0.0 {
        return "n/a".to_owned();
    }
    if c.unpriced > 0.0 {
        format!(
            "{} (+{} unpriced)",
            format_usd(Some(c.usd)),
            js_str(c.unpriced)
        )
    } else {
        format_usd(Some(c.usd))
    }
}

fn plural(n: f64, word: &str) -> String {
    format!(
        "{} {word}{}",
        js_str(n),
        if (n - 1.0).abs() < f64::EPSILON {
            ""
        } else {
            "s"
        }
    )
}

/// `s` when `n` is not 1.
fn s_of(n: f64) -> &'static str {
    if (n - 1.0).abs() < f64::EPSILON {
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
    let wall: f64 = stages.iter().map(|s| field(s, "wallMs")).sum();
    stages
        .iter()
        .map(|s| {
            let cost = field(s, "costUsd") + field(s, "subagentCostUsd");
            let checks = field(s, "checks");
            let checks = if checks == 0.0 {
                String::new()
            } else {
                let failed = field(s, "checkFailures");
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
            let reentries = field(s, "reentries");
            let tokens =
                field(s, "inputTokens") + field(s, "outputTokens") + field(s, "subagentTokens");
            format!(
                "{} {}{} {} {}  {} turns {}  {} tok{}{}  wait {}",
                pad_end(stage_label(text(s, "stage")), 13),
                pad_start(&format!("{}×", js_str(field(s, "entries"))), 4),
                if reentries == 0.0 {
                    "     ".to_owned()
                } else {
                    format!(" (+{})", js_str(reentries))
                },
                pad_start(&duration(field(s, "wallMs")), 7),
                pad_start(&pct(field(s, "wallMs"), wall), 5),
                pad_start(&js_str(field(s, "turns")), 4),
                pad_start(&duration(field(s, "turnMs")), 7),
                pad_start(&format_tokens(tokens), 6),
                if cost > 0.0 {
                    format!("  {}", format_usd(Some(cost)))
                } else {
                    String::new()
                },
                checks,
                duration(field(s, "externalWaitMs")),
            )
        })
        .collect()
}

/// One line per case: source, rule, count, workspaces hit and when it was last seen.
#[must_use]
pub(crate) fn denial_table_lines(rows: &[Value], now: f64) -> Vec<String> {
    rows.iter()
        .map(|r| {
            let spaces = r
                .get("workspaces")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            format!(
                "{} {} {}  {}  last {}",
                pad_end(text(r, "source"), 10),
                pad_end(&cut(text(r, "rule"), 56), 56),
                pad_start(&format!("{}×", js_str(field(r, "count"))), 6),
                pad_start(&format!("{spaces} ws"), 6),
                ago(now - field(r, "lastAt")),
            )
        })
        .collect()
}

/// Check groups, slowest first, then by name.
fn top_groups(s: &Summary) -> Vec<(&str, &GroupTally)> {
    let mut groups: Vec<(&str, &GroupTally)> = s.groups.iter().collect();
    groups.sort_by(|(ka, a), (kb, b)| {
        b.tally
            .ms
            .total_cmp(&a.tally.ms)
            .then_with(|| crate::repos::locale_compare(ka, kb))
    });
    groups
}

/// The involvement lines of a summary, or none when there was none.
fn human_lines(h: &HumanStats) -> Vec<String> {
    if h.prompts == 0.0 && h.questions_asked == 0.0 && h.permissions_asked == 0.0 {
        return Vec::new();
    }
    let measured = if h.measured > 0.0 {
        let mean = round_js(h.chars / h.measured);
        format!(
            ", {} chars, mean {}, longest {}",
            js_str(h.chars),
            js_str(mean),
            js_str(h.max_chars)
        )
    } else {
        String::new()
    };
    let mut lines = vec![format!(
        "human    {}{}{measured}",
        plural(h.prompts, "prompt"),
        if h.auto > 0.0 {
            format!(" (+{} automated)", js_str(h.auto))
        } else {
            String::new()
        }
    )];
    if h.measured > 0.0 {
        let labels = ["≤20", "≤100", "≤500", "≤2000", ">2000"];
        let parts: Vec<String> = labels
            .iter()
            .zip(h.buckets.iter())
            .map(|(l, n)| format!("{l} {}", js_str(*n)))
            .collect();
        lines.push(format!("lengths  {}", parts.join("  ")));
    }
    lines.push(format!(
        "asked    questions {} ({} answered, {} declined)  permissions {} ({} allowed, {} declined)",
        js_str(h.questions_asked),
        js_str(h.questions_answered),
        js_str(h.questions_declined),
        js_str(h.permissions_asked),
        js_str(h.permissions_answered),
        js_str(h.permissions_declined),
    ));
    lines
}

/// Plain-text token lines: input, output, cache and context sizes.
fn token_lines(s: &Summary) -> Vec<String> {
    let t = &s.tokens;
    let a = &t.totals;
    let all = a.input + a.cache_create + a.cache_read;
    let hit = if all > 0.0 {
        format!("{}%", to_fixed(a.cache_read / all * 100.0, 1))
    } else {
        "n/a".to_owned()
    };
    let mean = if t.turns > 0.0 {
        t.context_sum / t.turns
    } else {
        0.0
    };
    vec![
        format!(
            "  tokens   in {}  out {} (thinking {})  cache write {}  cache read {}  hit rate {hit}",
            format_tokens(a.input),
            format_tokens(a.output),
            format_tokens(a.thinking),
            format_tokens(a.cache_create),
            format_tokens(a.cache_read),
        ),
        format!(
            "  context  mean {} per turn, peak {}; {} API call{} in {} turn{}{}",
            format_tokens(mean),
            format_tokens(t.peak_context),
            js_str(a.calls),
            s_of(a.calls),
            js_str(t.turns),
            s_of(t.turns),
            if t.sidechain_calls > 0.0 {
                format!(", {} by subagents", js_str(t.sidechain_calls))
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
            "  subagent {}, {} (side by side), {} tokens over {} measured, cost {}",
            plural(fan.tally.count, "run"),
            duration(fan.tally.ms),
            format_tokens(tokens.input + tokens.cache_create + tokens.cache_read + tokens.output),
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
    let check_ms: f64 = sum.checks.iter().map(|(_, c)| c.tally.ms).sum();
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
            .map(|l| format!("  {l}")),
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
            .map(|(t, v)| format!("{t} {}× {}", js_str(v.count), duration(v.ms)))
            .collect();
        lines.push(format!("  tools    {}", parts.join("  ")));
    }
    for (group, check) in top_groups(sum) {
        lines.push(format!(
            "  check    {group} {}× {} ({}){}, queued {}",
            js_str(check.tally.count),
            duration(check.tally.ms),
            pct(check.tally.ms, check_ms),
            if check.failed > 0.0 {
                format!(" ({} failed)", js_str(check.failed))
            } else {
                String::new()
            },
            duration(check.queued_ms),
        ));
    }
    lines.extend(
        stage_table_lines(stages)
            .into_iter()
            .map(|l| format!("  stage    {l}")),
    );
    lines.extend(
        denial_table_lines(denials, now)
            .into_iter()
            .map(|l| format!("  denied   {l}")),
    );
    lines
}

/// One plain-text line for a command row (`commandRows`).
#[must_use]
pub(crate) fn command_line(c: &Value) -> String {
    let count = field(c, "count");
    let failed = field(c, "failed");
    let full = c
        .get("fulls")
        .and_then(Value::as_array)
        .and_then(|f| f.first())
        .and_then(Value::as_str)
        .filter(|f| !f.is_empty());
    format!(
        "{} {} {} {}× total {} mean {} worst {}{}{}",
        pad_end(text(c, "label"), 28),
        pad_end(text(c, "source"), 5),
        pad_end(text(c, "cls"), 9),
        pad_start(&js_str(count), 5),
        duration(field(c, "ms")),
        duration(if count > 0.0 {
            field(c, "ms") / count
        } else {
            0.0
        }),
        duration(field(c, "maxMs")),
        if failed > 0.0 {
            format!(" {} failed", js_str(failed))
        } else {
            String::new()
        },
        full.map_or_else(String::new, |f| format!("  {f}")),
    )
}

/// Plain-text lines for one repo: its check time by group, with each group's share.
#[must_use]
pub(crate) fn repo_lines(r: &Value) -> Vec<String> {
    let count = field(r, "count");
    let failed = field(r, "failed");
    let mut lines = vec![format!(
        "{}: {} check run{}, {} running, {} queued{}",
        text(r, "repo"),
        js_str(count),
        s_of(count),
        duration(field(r, "ms")),
        duration(field(r, "queuedMs")),
        if failed > 0.0 {
            format!(", {} failed", js_str(failed))
        } else {
            String::new()
        },
    )];
    let mut groups: Vec<(&String, &Value)> = r
        .get("groups")
        .and_then(Value::as_object)
        .map_or_default(|g| g.iter().collect());
    groups.sort_by(|(ka, a), (kb, b)| {
        field(b, "ms")
            .total_cmp(&field(a, "ms"))
            .then_with(|| crate::repos::locale_compare(ka, kb))
    });
    for (group, g) in groups {
        let first = g
            .get("fulls")
            .and_then(Value::as_array)
            .and_then(|f| f.first())
            .and_then(Value::as_str)
            .unwrap_or_default();
        let gfailed = field(g, "failed");
        lines.push(format!(
            "  {} {}× {} ({}){}  queued {}  {first}",
            pad_end(group, 14),
            js_str(field(g, "count")),
            duration(field(g, "ms")),
            pct(field(g, "ms"), field(r, "ms")),
            if gfailed > 0.0 {
                format!(" {} failed", js_str(gfailed))
            } else {
                String::new()
            },
            duration(field(g, "queuedMs")),
        ));
    }
    lines
}

/// `mergeDenialRows`: per-workspace rows added into one list, most refused first.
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
        if let Some(c) = cases
            .iter_mut()
            .find(|c| c.source == source && c.rule == rule)
        {
            c.count += field(row, "count");
            c.last_at = c.last_at.max(field(row, "lastAt"));
            c.workspaces.extend(workspaces);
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
    cases.sort_by(|a, b| -> Ordering {
        b.count
            .total_cmp(&a.count)
            .then_with(|| b.last_at.total_cmp(&a.last_at))
            .then_with(|| crate::reclaims::locale_cmp(&a.rule, &b.rule))
    });
    cases
        .into_iter()
        .map(|c| {
            serde_json::json!({
                "source": c.source,
                "rule": c.rule,
                "count": crate::num::num(c.count),
                "workspaces": c.workspaces.into_iter().collect::<Vec<_>>(),
                "lastAt": crate::num::num(c.last_at),
            })
        })
        .collect()
}
